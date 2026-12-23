//! `langspan dispatch` (issue #883, [ADR 0059](../docs/adr/0059-dispatch-agents-from-an-issue-queue.md)):
//! keep up to N agents working through an ordered queue of GitHub issues in
//! one checkout.
//!
//! Each pass reads the open issues through the person's own `gh`, the
//! integration branch's `Fixes #N` commits and the coordinator's live
//! headless sessions, chooses what to start (`choose`, pure), and starts
//! each pick as wake starts its host: the host found on `PATH`, a fixed
//! command line with no permission-skipping flag, in a process group of its
//! own. Every start is appended to `dispatch/started.jsonl` in the state
//! directory, with the prompt it was given and its output log beside it.
//! GitHub text is data: of an issue only its number and label names are
//! kept, and its title is matched against fixed words and dropped.

// layer: application

pub(crate) mod failures;
mod host;
pub(crate) mod worker_commit_channel;
mod worker_commit_evidence;
mod worker_commit_native;
mod worker_commit_policy;
pub(crate) mod worker_commit_publisher;
mod worker_commit_safety;
pub use host::Host;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::Write as _,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::{Duration, Instant},
};

use langspan_core::{LivenessStatus, ProcessIdentity};
use serde::{Deserialize, Serialize};

use crate::{Error, fs::local};

/// The directory in the state directory that holds the records.
const DIR: &str = "dispatch";
const RECORDS: &str = "started.jsonl";
const LOCK: &str = "loop.lock";
const RECORDS_LIMIT: u64 = 8 << 20;
const QUEUE_LIMIT: u64 = 1 << 20;
const PROMPT_LIMIT: u64 = 256 << 10;
/// Cursor print mode takes the prompt as one argument. Stay under a typical
/// `ARG_MAX` with room for the environment.
const CURSOR_ARG_LIMIT: usize = 64 << 10;
const SETTINGS_LIMIT: u64 = 1 << 20;
/// A line of the prompt template that starts the part given only on a retry.
const RETRY_MARKER: &str = "<!-- retry -->";
/// Words in a title that make an untyped issue an enabler (tests, CI,
/// refactoring), matched whole and without case.
const ENABLER_WORDS: [&str; 8] = [
    "test", "tests", "ci", "refactor", "flaky", "lint", "ratchet", "helpers",
];
/// Labels that keep an issue from being started or queued.
const HELD_LABELS: [&str; 2] = ["blocked", "needs-owner"];
/// The bound on every Git and `gh` call of one pass.
const PASS_LIMIT: Duration = Duration::from_secs(120);
/// The highest number of issues the queue may list.
const MAX_QUEUE: usize = 2000;
/// How many integration-branch commits are read for `Fixes #N`.
const LANDED_COMMITS: &str = "-300";

/// One line of the queue file: an issue and the issues it waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    issue: u64,
    needs: Vec<u64>,
}

/// The class of work an issue is, as the work-mix policy names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Feature,
    Bug,
    Enabler,
}

impl Class {
    fn share<T>(self, [feature, bug, enabler]: &mut [T; 3]) -> &mut T {
        match self {
            Self::Feature => feature,
            Self::Bug => bug,
            Self::Enabler => enabler,
        }
    }
}

/// What a pass keeps of an open issue.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Issue {
    text_digest: String,
    labels: Vec<String>,
    class: Class,
    epic: bool,
}

impl Issue {
    /// From GitHub's label names and title; the title is not kept.
    fn new(labels: Vec<String>, title: &str, body: &str) -> Self {
        let has = |name: &str| labels.iter().any(|label| label == name);
        let has_word = |words: &[&str]| {
            title
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| words.iter().any(|k| w.eq_ignore_ascii_case(k)))
        };
        let class = if has("bug") || has("type: bug") {
            Class::Bug
        } else if has("type: enabler") {
            Class::Enabler
        } else if has("type: story") {
            Class::Feature
        } else if has_word(&ENABLER_WORDS) {
            Class::Enabler
        } else {
            Class::Feature
        };
        let epic = has("type: epic") || has_word(&["epic"]);
        Self {
            text_digest: crate::ids::wire_id("issue-text", &[title, body]),
            labels,
            class,
            epic,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.labels.iter().any(|label| label == name)
    }

    fn area(&self) -> Option<&str> {
        self.labels
            .iter()
            .find(|l| l.starts_with("area:"))
            .map(String::as_str)
    }
}

/// The two models a pass chooses between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Models {
    pub host: Host,
    pub model: String,
    pub strong: String,
}

/// What `choose` decides from.
struct Input<'a> {
    queue: &'a [Entry],
    open: &'a BTreeMap<u64, Issue>,
    /// Issues a commit on the integration branch says it fixes.
    landed: &'a BTreeSet<u64>,
    /// Issues the owner parked; none starts.
    parked: &'a BTreeSet<u64>,
    /// The issue each working agent names, `None` for one that names none.
    working: &'a [Option<u64>],
    /// Earlier starts of each issue.
    attempts: &'a BTreeMap<u64, u32>,
    max: usize,
    /// Feature, bug and enabler shares in percent.
    mix: [u64; 3],
    per_area: Option<u64>,
    models: &'a Models,
}

/// An agent to start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pick {
    pub host: Host,
    pub issue: u64,
    pub attempt: u32,
    pub model: String,
    pub effort: &'static str,
}

struct Share<'a> {
    percent: u64,
    slots: u64,
    working: u64,
    waiting: VecDeque<(usize, &'a Entry)>,
}

fn reservations<'a>(input: &Input<'a>) -> [Share<'a>; 3] {
    let max = input.max as u64;
    let mut shares = input.mix.map(|percent| Share {
        percent,
        slots: max * percent / 100,
        working: 0,
        waiting: VecDeque::new(),
    });
    let extra = max - shares.iter().map(|share| share.slots).sum::<u64>();
    let [feature, bug, enabler] = &mut shares;
    let mut by_remainder = [bug, enabler, feature];
    by_remainder.sort_by_key(|share| std::cmp::Reverse(max * share.percent % 100));
    for share in by_remainder.into_iter().take(extra as usize) {
        share.slots += 1;
    }
    for issue in input
        .working
        .iter()
        .flatten()
        .filter_map(|n| input.open.get(n))
    {
        issue.class.share(&mut shares).working += 1;
    }
    shares
}

/// For each queued issue looked at, in queue order, the agent to start or
/// why none starts. Looking stops once every slot is taken.
fn choose(input: &Input) -> Vec<(u64, Result<Pick, String>)> {
    let mut working: Vec<Option<u64>> = input.working.to_vec();
    let mut verdicts = Vec::new();
    let mut shares = reservations(input);
    for entry in input.queue {
        if working.len() >= input.max {
            break;
        }
        let verdict = verdict(input, &working, entry).and_then(|(class, pick)| {
            let share = class.share(&mut shares);
            if share.working >= share.slots {
                share.waiting.push_back((verdicts.len(), entry));
                return Err(match (share.slots, share.working) {
                    (0, _) => "no slots reserved for its class".into(),
                    (slots, working) if working > slots => {
                        format!(
                            "{working} agents of its class already work, above its share of {slots}"
                        )
                    }
                    (_, working) => {
                        format!("{working} agent(s) of its class already work, its share")
                    }
                });
            }
            share.working += 1;
            working.push(Some(pick.issue));
            Ok(pick)
        });
        verdicts.push((entry.issue, verdict));
    }
    while working.len() < input.max {
        let Some(chosen) = shares
            .iter()
            .enumerate()
            .filter_map(|(index, share)| {
                share
                    .waiting
                    .front()
                    .map(|queued| (index, queued.0, share.percent, share.working))
            })
            .max_by(
                |(_, pos_a, percent_a, working_a), (_, pos_b, percent_b, working_b)| {
                    (percent_a * (working_b + 1))
                        .cmp(&(percent_b * (working_a + 1)))
                        .then_with(|| pos_b.cmp(pos_a))
                },
            )
            .map(|(index, ..)| index)
        else {
            break;
        };
        let Some((position, entry)) = shares
            .get_mut(chosen)
            .and_then(|share| share.waiting.pop_front())
        else {
            break;
        };
        if verdicts.get(position).is_none() {
            break;
        }
        let started = verdict(input, &working, entry).map(|(_, pick)| pick);
        match (&started, shares.get_mut(chosen)) {
            (Ok(pick), Some(share)) => {
                working.push(Some(pick.issue));
                share.working += 1;
            }
            (Err(_), _) => {}
            (Ok(_), None) => break,
        }
        if let Some((_, result)) = verdicts.get_mut(position) {
            *result = started;
        }
    }
    verdicts
}

fn verdict(input: &Input, working: &[Option<u64>], entry: &Entry) -> Result<(Class, Pick), String> {
    let n = entry.issue;
    let issue = input.open.get(&n).ok_or("not open")?;
    if issue.epic {
        return Err("an epic: queue its tasks instead".into());
    }
    if let Some(label) = HELD_LABELS.iter().find(|label| issue.has(label)) {
        return Err(format!("labeled {label}"));
    }
    if input.parked.contains(&n) {
        return Err("parked".into());
    }
    if working.contains(&Some(n)) {
        return Err("an agent is working on it".into());
    }
    let attempts = input.attempts.get(&n).copied().unwrap_or(0);
    if attempts > 0 && input.landed.contains(&n) {
        return Err("landed; waits for the issue to close".into());
    }
    if let Some(need) = (entry.needs.iter())
        .find(|need| input.open.contains_key(need) && !input.landed.contains(need))
    {
        return Err(format!("waits for #{need}"));
    }
    if let (Some(area), Some(limit)) = (issue.area(), input.per_area)
        && working
            .iter()
            .flatten()
            .filter_map(|n| input.open.get(n))
            .filter(|other| other.area() == Some(area))
            .count() as u64
            >= limit
    {
        return Err(format!("{area} has {limit} agent(s) working, its limit"));
    }
    let strong = attempts > 0
        || issue.has("security")
        || (issue.has("size: L") && issue.class != Class::Bug)
        || (issue.has("P1") && issue.class == Class::Bug);
    let labeled = (issue.labels.iter()).find_map(|l| l.strip_prefix("model: "));
    let (model, effort) = input
        .models
        .select(labeled.filter(|_| attempts == 0), strong);
    Ok((
        issue.class,
        Pick {
            host: input.models.host,
            issue: n,
            attempt: attempts + 1,
            model,
            effort,
        },
    ))
}

/// The queue file: one issue a line, `ISSUE [NEEDS]`, where NEEDS is `-` or
/// issue numbers separated by commas; `#` starts a comment line.
fn parse_queue(text: &str) -> Result<Vec<Entry>, Error> {
    let number = |word: &str, line: usize| -> Result<u64, Error> {
        (word.parse::<u64>().ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("queue line {line}: {word:?} is not an issue number").into())
    };
    let mut entries: Vec<Entry> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace();
        let Some(first) = words.next().filter(|word| !word.starts_with('#')) else {
            continue;
        };
        let issue = number(first, index + 1)?;
        let needs = match words.next() {
            None | Some("-") => Vec::new(),
            Some(list) => (list.split(','))
                .map(|word| number(word, index + 1))
                .collect::<Result<_, _>>()?,
        };
        if !entries.iter().any(|entry| entry.issue == issue) {
            entries.push(Entry { issue, needs });
        }
    }
    if entries.len() > MAX_QUEUE {
        return Err(format!(
            "the queue lists {} issues; at most {MAX_QUEUE}",
            entries.len()
        )
        .into());
    }
    Ok(entries)
}

/// The prompt for `pick` from `template`: `{issue}`, `{repo}`, `{attempt}`
/// and `{log}` (the last attempt's output log) filled in, and the text from
/// a `RETRY_MARKER` line on given only on a retry.
fn render(template: &str, pick: &Pick, repo: &str, log: &str) -> String {
    let text: String = template
        .split_inclusive('\n')
        .take_while(|line| pick.attempt > 1 || line.trim_end() != RETRY_MARKER)
        .filter(|line| line.trim_end() != RETRY_MARKER)
        .collect();
    text.replace("{issue}", &pick.issue.to_string())
        .replace("{repo}", repo)
        .replace("{attempt}", &pick.attempt.to_string())
        .replace("{log}", log)
}

/// Up to `count` open issues not in `present`, highest priority first by
/// their labels, then oldest first. Epics and held issues are left out.
fn refill(open: &BTreeMap<u64, Issue>, present: &BTreeSet<u64>, count: usize) -> Vec<u64> {
    const WEIGHTS: [(&str, u32); 6] = [
        ("P1", 40),
        ("P2", 20),
        ("moscow: must", 30),
        ("moscow: should", 15),
        ("roadmap", 10),
        ("bug", 8),
    ];
    let mut ranked: Vec<(u32, u64)> = open
        .iter()
        .filter(|(n, issue)| {
            !present.contains(n) && !issue.epic && !HELD_LABELS.iter().any(|l| issue.has(l))
        })
        .map(|(&n, issue)| {
            let score = WEIGHTS
                .iter()
                .filter(|(label, _)| issue.has(label))
                .map(|(_, pts)| *pts)
                .sum();
            (score, n)
        })
        .collect();
    ranked.sort_by_key(|&(score, n)| (std::cmp::Reverse(score), n));
    ranked.into_iter().take(count).map(|(_, n)| n).collect()
}

/// One start, as `started.jsonl` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Started {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) offer: Option<failures::Offer>,
    pub host: Host,
    pub issue: u64,
    pub attempt: u32,
    pub model: String,
    /// The host process; `None` for an attempt recorded without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessIdentity>,
    pub at_ms: u64,
    pub log: String,
    /// Enrolled worker-commit job ID when started under ADR 0062 policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// Trusted worker session identity bound at launch for an enrolled job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Local commit SHAs recorded by the trusted publisher for this job.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
}

/// Every start recorded in `state_dir`, oldest first. A line LangSpan
/// before 0.29 recorded, without its host, is skipped with one warning.
pub fn records(state_dir: &Path) -> Result<Vec<Started>, Error> {
    let path = state_dir.join(DIR).join(RECORDS);
    let Some(bytes) = local::read_private(&path, RECORDS_LIMIT)? else {
        return Ok(Vec::new());
    };
    let mut skipped = 0usize;
    let mut started = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut record: Started = match serde_json::from_str(line) {
            Ok(record) => record,
            Err(e) if e.to_string().starts_with("missing field `host`") => {
                skipped += 1;
                continue;
            }
            Err(e) => {
                return Err(crate::text::newer_record(&path, &e)
                    .unwrap_or_else(|| {
                        format!("{}: a line is not a start record: {e}", path.display())
                    })
                    .into());
            }
        };
        if let Some(job_id) = &record.job_id {
            let recorded = worker_commit_channel::load_job_commits(state_dir, job_id)?;
            if !recorded.is_empty() {
                record.commits = recorded;
            }
        }
        started.push(record);
    }
    if skipped > 0 {
        crate::text::log_line::log_json(
            &serde_json::json!({"level": "warn", "message": skipped_before_0_29(&path, skipped)}),
        );
    }
    Ok(started)
}

fn skipped_before_0_29(path: &Path, skipped: usize) -> String {
    format!(
        "{}: skipped {skipped} start record(s) recorded by LangSpan < 0.29, which this version does not read",
        path.display()
    )
}

/// The records whose host process still runs, or whose state could not be
/// read, which counts as running.
pub fn running(records: &[Started]) -> Vec<&Started> {
    let (live, processes): (Vec<_>, Vec<_>) = records
        .iter()
        .filter_map(|r| Some((r, r.process.clone()?)))
        .unzip();
    live.into_iter()
        .zip(crate::process::probe_all(&processes))
        .filter_map(|(r, status)| (status != LivenessStatus::Exited).then_some(r))
        .collect()
}

/// The loop's lock in `state_dir`, held until the file is dropped: a second
/// loop would start every agent twice.
pub fn lock(state_dir: &Path) -> Result<std::fs::File, Error> {
    use std::io::{Read as _, Seek as _};
    let dir = state_dir.join(DIR);
    local::private_directory(&dir)?;
    let mut file = local::private_file(&dir.join(LOCK), true)?;
    if file.try_lock().is_err() {
        let mut holder = String::new();
        let _ = file.take(32).read_to_string(&mut holder);
        return Err(format!(
            "another dispatch loop runs for this state directory (process {}); stop it first",
            holder.trim()
        )
        .into());
    }
    file.set_len(0)?;
    file.rewind()?;
    write!(file, "{}", std::process::id())?;
    Ok(file)
}

/// The process holding the loop's lock in `state_dir`, if one does.
pub fn loop_holder(state_dir: &Path) -> Option<u32> {
    let path = state_dir.join(DIR).join(LOCK);
    let file = local::private_file(&path, false).ok()?;
    if file.try_lock().is_ok() {
        return None;
    }
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Where a dispatcher runs and what it starts.
#[derive(Debug, Clone)]
pub struct Setup {
    pub root: PathBuf,
    pub state_dir: PathBuf,
    /// The host program, an absolute path.
    pub host: PathBuf,
    pub queue: PathBuf,
    pub parked: Option<PathBuf>,
    /// The prompt template files, joined in order.
    pub prompts: Vec<PathBuf>,
    /// A Claude Code settings file given to every agent with `--settings`.
    pub host_settings: Option<PathBuf>,
    pub models: Models,
    pub max: usize,
    /// Issues to add to the queue when slots stay free; 0 adds none.
    pub refill: usize,
}

/// What one pass did, or with `dry_run` would do.
#[derive(Debug, Default, Serialize)]
pub struct Pass {
    pub repository: String,
    pub onto: String,
    pub working: usize,
    pub verdicts: Vec<Verdict>,
    pub started: Vec<Started>,
    pub queued: Vec<u64>,
}

#[derive(Debug, Serialize)]
pub struct Verdict {
    pub issue: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Pick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// Refuse to start agents whose settings skip permission prompts: the
/// checkout's project and local Claude Code settings, which a dispatched
/// agent loads, and the settings file given to it.
pub fn check_settings(setup: &Setup) -> Result<(), Error> {
    match setup.models.host {
        Host::ClaudeCode => {}
        Host::Codex | Host::Cursor => {
            if setup.host_settings.is_some() {
                let name = if setup.models.host == Host::Codex {
                    "Codex"
                } else {
                    "this host"
                };
                return Err(
                    format!("--host-settings is for Claude Code. Remove it for {name}.").into(),
                );
            }
            return Ok(());
        }
    }
    let claude = setup.root.join(".claude");
    let files = [
        claude.join("settings.json"),
        claude.join("settings.local.json"),
    ];
    for path in files.iter().chain(setup.host_settings.as_ref()) {
        let bytes = match std::fs::metadata(path) {
            Ok(meta) if meta.len() > SETTINGS_LIMIT => {
                return Err(format!("{} exceeds {SETTINGS_LIMIT} bytes", path.display()).into());
            }
            Ok(_) => std::fs::read(path)?,
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && Some(path) != setup.host_settings.as_ref() =>
            {
                continue;
            }
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;
        if value.pointer("/permissions/defaultMode") == Some(&"bypassPermissions".into()) {
            return Err(format!(
                "{} sets permissions.defaultMode to bypassPermissions; dispatch never starts an agent that skips permission prompts. Remove it, or start agents another way",
                path.display()
            )
            .into());
        }
    }
    Ok(())
}

type WorkerCleanup = Box<dyn FnOnce() -> Vec<String> + Send>;

/// One pass: read, choose, and unless `dry_run`, start the picks and
/// refill the queue. The started hosts (plus optional enrolled worker-commit
/// channel finalizers) are returned for the caller to reap.
#[allow(clippy::type_complexity)]
pub fn pass(
    setup: &Setup,
    dry_run: bool,
    candidate_tree: impl FnOnce(Instant) -> Result<String, Error>,
) -> Result<(Pass, Vec<(Child, Option<WorkerCleanup>)>), Error> {
    let deadline = Instant::now() + PASS_LIMIT;
    let config = crate::checks::landing::gate::read(&setup.root, "HEAD", deadline)?;
    let (remote, onto) = (config.remote.as_str(), config.onto.as_str());
    let fetched = crate::git::run_with_env(
        &setup.root,
        &["fetch", "-q", remote, onto],
        &[],
        deadline,
        4096,
    );
    if !fetched.is_ok_and(|(status, _)| status.success()) {
        return Err(format!(
            "git fetch {remote} {onto} failed in {}; check the remote",
            setup.root.display()
        )
        .into());
    }
    let branch = format!("{remote}/{onto}");
    let policy = crate::work_mix::policy::read(&setup.root, &branch, deadline)?
        .unwrap_or(crate::work_mix::policy::NONE_DECLARED);
    let repository = repository(&setup.root, remote, deadline)?;
    let open = open_issues(&repository, deadline)?;
    let landed = landed(&setup.root, &branch, deadline)?;
    let queue_text = read_text(&setup.queue, QUEUE_LIMIT)?;
    let queue = parse_queue(&queue_text)?;
    let mut parked: BTreeSet<u64> = match &setup.parked {
        Some(path) => parse_queue(&read_text(path, QUEUE_LIMIT)?)?
            .into_iter()
            .map(|e| e.issue)
            .collect(),
        None => BTreeSet::new(),
    };
    let _decision = if dry_run {
        None
    } else {
        Some(failures::decision_lock(&setup.state_dir)?)
    };
    let records = records(&setup.state_dir)?;
    let root = setup.root.canonicalize()?;
    let blocked = failures::History::matching(
        setup,
        &repository,
        &records,
        &open,
        candidate_tree,
        deadline,
        dry_run,
    )?;
    parked.extend(blocked.keys().copied());
    let mut attempts: BTreeMap<u64, u32> = BTreeMap::new();
    for record in &records {
        let count = attempts.entry(record.issue).or_default();
        *count = (*count).max(record.attempt);
    }
    let working = working(setup, &records)?;
    let input = Input {
        queue: &queue,
        open: &open,
        landed: &landed,
        parked: &parked,
        working: &working,
        attempts: &attempts,
        max: setup.max,
        mix: policy.mix,
        per_area: policy.per_area,
        models: &setup.models,
    };
    let chosen = choose(&input);
    if !dry_run && chosen.iter().any(|(_, verdict)| verdict.is_ok()) {
        setup.models.host.ready(setup)?;
    }
    let mut pass = Pass {
        repository: repository.clone(),
        onto: branch,
        working: working.len(),
        ..Pass::default()
    };
    let mut children = Vec::new();
    for (issue, verdict) in chosen {
        let (start, skipped) = match verdict {
            Ok(pick) => {
                if !dry_run {
                    let last = records.iter().rev().find(|r| r.issue == issue);
                    let offer = failures::Offer {
                        root: root.clone(),
                        repository: repository.clone(),
                        issue_text: open
                            .get(&issue)
                            .ok_or("selected issue is no longer open")?
                            .text_digest
                            .clone(),
                    };
                    let (started, child, cleanup) = start(setup, &pick, offer, last)?;
                    pass.started.push(started);
                    children.push((child, cleanup));
                }
                (Some(pick), None)
            }
            Err(why) => (None, Some(blocked.get(&issue).cloned().unwrap_or(why))),
        };
        pass.verdicts.push(Verdict {
            issue,
            start,
            skipped,
        });
    }
    let free = setup.max.saturating_sub(working.len() + pass.started.len());
    if setup.refill > 0 && free > 2 {
        let mut present: BTreeSet<u64> = queue.iter().map(|entry| entry.issue).collect();
        present.extend(&parked);
        pass.queued = refill(&open, &present, setup.refill);
        if !dry_run && !pass.queued.is_empty() {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&setup.queue)?;
            if !queue_text.is_empty() && !queue_text.ends_with('\n') {
                file.write_all(b"\n")?;
            }
            for n in &pass.queued {
                writeln!(file, "{n} -")?;
            }
        }
    }
    Ok((pass, children))
}

fn read_text(path: &Path, limit: u64) -> Result<String, Error> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > limit {
        return Err(format!("{} exceeds {limit} bytes", path.display()).into());
    }
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

/// `OWNER/NAME` of the GitHub repository `remote` names.
fn repository(root: &Path, remote: &str, deadline: Instant) -> Result<String, Error> {
    let key = format!("remote.{remote}.url");
    let url = crate::git::output(root, &["config", "--get", &key], deadline, 4096)
        .map_err(|e| format!("{root:?} has no remote {remote}: {e}"))?;
    crate::git::github::repository(String::from_utf8_lossy(&url).trim()).ok_or_else(|| {
        format!("the remote {remote} is not a GitHub repository; dispatch reads its issues").into()
    })
}

#[derive(Deserialize)]
struct GhIssue {
    number: u64,
    title: String,
    body: Option<String>,
    labels: Vec<GhLabel>,
    pull_request: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct GhLabel {
    name: String,
}

/// The open issues, through `gh api`, a page of 100 at a time, at most 1,000.
fn open_issues(repository: &str, deadline: Instant) -> Result<BTreeMap<u64, Issue>, Error> {
    let path = std::env::var_os("PATH");
    let gh = crate::git::github::find(path.as_deref())
        .ok_or("gh is not on PATH; dispatch reads the open issues with the person's own gh")?;
    let mut open = BTreeMap::new();
    for page in 1..=10 {
        let endpoint = format!("repos/{repository}/issues?state=open&per_page=100&page={page}");
        let args = ["api", "--method", "GET", &endpoint];
        let (code, out) = crate::git::github::run(&gh, &args, deadline, true)?;
        if code != Some(0) {
            return Err(
                format!("gh api {endpoint} failed; check that gh auth status passes").into(),
            );
        }
        let items: Vec<GhIssue> = serde_json::from_slice(&out)
            .map_err(|e| format!("gh api {endpoint} answered something other than issues: {e}"))?;
        let count = items.len();
        for item in items.into_iter().filter(|item| item.pull_request.is_none()) {
            let labels = item.labels.into_iter().map(|label| label.name).collect();
            open.insert(
                item.number,
                Issue::new(
                    labels,
                    &item.title,
                    item.body.as_deref().unwrap_or_default(),
                ),
            );
        }
        if count < 100 {
            break;
        }
    }
    Ok(open)
}

/// The issues the newest commits of `branch` say they fix.
fn landed(root: &Path, branch: &str, deadline: Instant) -> Result<BTreeSet<u64>, Error> {
    let args = ["log", LANDED_COMMITS, "--format=%B%x00", branch, "--"];
    let out = crate::git::output(root, &args, deadline, 16 << 20)
        .map_err(|e| format!("cannot read {branch}'s commits: {e}"))?;
    let mut issues = BTreeSet::new();
    for message in String::from_utf8_lossy(&out).split('\0') {
        crate::checks::landing::gate::fixed_issues(message, &mut issues);
    }
    Ok(issues)
}

/// The issue each agent working in the checkout names: the live hosts this
/// dispatcher started, and the coordinator's live headless sessions there,
/// each process once. A coordinator that cannot be asked fails the pass.
fn working(setup: &Setup, records: &[Started]) -> Result<Vec<Option<u64>>, Error> {
    let mut by_pid: BTreeMap<u32, Option<u64>> = BTreeMap::new();
    for record in running(records) {
        if let Some(process) = &record.process {
            by_pid.insert(process.pid, Some(record.issue));
        }
    }
    let parts = ["workspaces", "sessions", "session_liveness", "activity"];
    let (state, _) = crate::ipc::client::status_from(&setup.state_dir, &parts)
        .map_err(|e| format!("cannot count the agents working: coordinator: {e}"))?;
    let root = std::fs::canonicalize(&setup.root)?;
    let here: BTreeSet<&str> = (state.workspaces().values())
        .filter(|w| std::fs::canonicalize(&w.root).ok().as_deref() == Some(root.as_path()))
        .map(|w| w.workspace_id.as_str())
        .collect();
    let (processes, issues): (Vec<ProcessIdentity>, Vec<Option<u64>>) = state
        .sessions()
        .values()
        .filter(|s| s.headless && here.contains(s.workspace_id.as_str()))
        .filter_map(|s| {
            let liveness = state.session_liveness().get(&s.session_id)?;
            let issue = state
                .activity()
                .get(&s.session_id)
                .and_then(|a| a.summary.as_deref())
                .and_then(crate::work_mix::issue_areas::issue_named);
            Some((liveness.process.clone(), issue))
        })
        .unzip();
    let statuses = crate::process::probe_all(&processes);
    for ((process, issue), status) in processes.into_iter().zip(issues).zip(statuses) {
        if status != LivenessStatus::Exited {
            let named = by_pid.entry(process.pid).or_insert(None);
            *named = named.or(issue);
        }
    }
    Ok(by_pid.into_values().collect())
}

/// Resolves the registered workspace ID for canonical `root` from the
/// coordinator; fails closed if the checkout is not registered.
fn registered_workspace_id(state_dir: &Path, canonical_root: &Path) -> Result<String, Error> {
    let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces"]).map_err(|e| {
        format!(
            "cannot enroll worker-commit job without registered workspace from coordinator: {e}"
        )
    })?;
    state
        .workspaces()
        .values()
        .find(|w| std::fs::canonicalize(&w.root).ok().as_deref() == Some(canonical_root))
        .map(|w| w.workspace_id.clone())
        .ok_or_else(|| {
            format!(
                "refusing worker-commit launch: checkout {} is not a registered LangSpan workspace",
                canonical_root.display()
            )
            .into()
        })
}

/// Start the host for `pick` in the checkout, with the rendered prompt on
/// its standard input and its output to a log, and record it.
fn start(
    setup: &Setup,
    pick: &Pick,
    offer: failures::Offer,
    last: Option<&Started>,
) -> Result<(Started, Child, Option<WorkerCleanup>), Error> {
    let mut template = String::new();
    for path in &setup.prompts {
        if !template.is_empty() && !template.ends_with("\n\n") {
            template.push('\n');
        }
        template.push_str(&read_text(path, PROMPT_LIMIT)?);
    }
    let previous = last.map_or("", |record| record.log.as_str());
    let prompt = render(&template, pick, &offer.repository, previous);
    if setup.models.host == Host::Cursor && prompt.len() > CURSOR_ARG_LIMIT {
        return Err(format!(
            "the prompt is {} bytes; print mode takes it as an argument, so keep the template under {CURSOR_ARG_LIMIT} bytes",
            prompt.len()
        )
        .into());
    }
    let dir = setup.state_dir.join(DIR);
    local::private_directory(&dir)?;
    let at_ms = crate::time::clock::now_ms();
    let name = format!("{}-{}-{at_ms}", pick.issue, pick.attempt);
    let prompt_path = dir.join(format!("{name}.prompt"));
    let log_path = dir.join(format!("{name}.log"));
    local::new_private_file(&prompt_path)
        .and_then(|mut file| file.write_all(prompt.as_bytes()))
        .map_err(|e| format!("{}: {e}", prompt_path.display()))?;
    let log =
        local::new_private_file(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
    let enrolled = setup.models.host == Host::Codex && host::codex_worker_commit_enrolled(setup)?;
    let (child, channel) = if enrolled {
        let (child, channel) = worker_commit_native::start(setup, pick, &prompt, log, at_ms)?;
        (child, Some(channel))
    } else {
        let command = crate::process::group::GroupCommand::prepare(&setup.host, |command| {
            setup
                .models
                .host
                .configure_worker(command, setup, pick, None)?;
            let root = setup
                .root
                .canonicalize()
                .unwrap_or_else(|_| setup.root.clone());
            command.current_dir(&root);
            if setup.models.host == Host::Cursor {
                command.arg(&prompt).stdin(Stdio::null());
            } else {
                command.stdin(std::fs::File::open(&prompt_path)?);
            }
            command.stdout(log.try_clone()?).stderr(Stdio::from(log));
            Ok(())
        })?;
        let (child, _group) = command
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", setup.host.display()))?;
        (child, None)
    };
    let channel_env = channel.as_ref().map(|ch| ch.env());
    let started = Started {
        offer: Some(offer),
        host: setup.models.host,
        issue: pick.issue,
        attempt: pick.attempt,
        model: pick.model.clone(),
        process: crate::process::identify(child.id()).ok(),
        at_ms,
        log: log_path.to_string_lossy().into_owned(),
        job_id: channel_env.as_ref().map(|e| e.job_id.clone()),
        session_id: channel_env.as_ref().map(|e| e.session_id.clone()),
        commits: Vec::new(),
    };
    let mut file = local::private_file(&dir.join(RECORDS), true)?;
    std::io::Seek::seek(&mut file, std::io::SeekFrom::End(0))?;
    let mut line = serde_json::to_vec(&started)?;
    line.push(b'\n');
    file.write_all(&line)?;
    let cleanup: Option<WorkerCleanup> = channel.map(|ch| {
        let cb: WorkerCleanup = Box::new(move || ch.finish());
        cb
    });
    Ok((started, child, cleanup))
}

/// Confirms `worktree_root` is the canonical top-level directory of a Git
/// worktree, not a non-Git folder or subdirectory.
fn verify_git_worktree_root(worktree_root: &Path) -> Result<(), Error> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let out = crate::git::output(
        worktree_root,
        &["rev-parse", "--show-toplevel"],
        deadline,
        8192,
    )
    .map_err(|e| format!("{} is not a Git worktree: {e}", worktree_root.display()))?;
    let text = String::from_utf8(out).map_err(|_| "Git returned a non-UTF-8 worktree root")?;
    let toplevel = std::fs::canonicalize(text.trim()).map_err(|e| {
        format!(
            "cannot resolve Git worktree top-level for {}: {e}",
            worktree_root.display()
        )
    })?;
    if toplevel != worktree_root {
        return Err(format!(
            "{} is inside Git worktree {}; pass the worktree's top-level canonical path",
            worktree_root.display(),
            toplevel.display()
        )
        .into());
    }
    Ok(())
}

/// Manages the owner-only per-worktree, per-branch worker-commit policy
/// (`langspan dispatch worker-commit enable|disable|status`) and sends typed
/// commit requests from an enrolled worker (`langspan dispatch worker-commit
/// request --request-id ID -m MESSAGE [--path PATH]...`) (ADR 0062, issue #981).
/// Returns `(exit_code, formatted_stdout)`.
#[allow(clippy::too_many_arguments)]
pub fn worker_commit(
    state_dir: &Path,
    action: &str,
    root: Option<&Path>,
    branch: Option<&str>,
    request_id: Option<&str>,
    message: Option<&str>,
    paths: &[String],
    json: bool,
) -> Result<(u8, String), Error> {
    let policy_file = worker_commit_policy::policy_path(state_dir);
    match action {
        "enable" => {
            let cwd;
            let worktree_root = match root {
                Some(path) => path,
                None => {
                    cwd = std::env::current_dir()?;
                    cwd.as_path()
                }
            };
            let branch = branch
                .ok_or("--branch BRANCH is required; pass an exact local branch name")?;
            let _ = worker_commit_policy::validate_worktree_root(worktree_root, true)?;
            let target = worker_commit_policy::normalize_local_branch(branch)?;
            verify_git_worktree_root(worktree_root)?;
            if host::current_local_branch(worktree_root)?.as_deref() != Some(&target) {
                return Err(format!(
                    "Cannot enroll {target}. Check out that local branch in the target worktree."
                ).into());
            }
            host::verify_codex_policy_boundary_for_prepare(state_dir, worktree_root, &[])?;
            local::private_directory(state_dir)?;
            host::verify_codex_policy_boundary(state_dir, worktree_root, &[])?;
            let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces"])?;
            if !state.workspaces().values().any(|workspace| {
                std::fs::canonicalize(&workspace.root).ok().as_deref() == Some(worktree_root)
            }) {
                return Err("Register this worktree with langspan workspace add before enrollment.".into());
            }
            let grant = worker_commit_policy::enable(state_dir, worktree_root, branch)?;
            if json {
                Ok((
                    0,
                    serde_json::to_string(&serde_json::json!({
                        "enabled": true,
                        "worktree_root": grant.worktree_root,
                        "branch": grant.branch,
                        "policy_path": policy_file,
                    }))?,
                ))
            } else {
                Ok((
                    0,
                    format!(
                        "Worker-commit policy is on for {} ({}). Enrolled Codex workers use a confined per-job commit channel with zero direct Git metadata write access.",
                        grant.worktree_root, grant.branch
                    ),
                ))
            }
        }
        "disable" => {
            let cwd;
            let worktree_root = match root {
                Some(path) => path,
                None => {
                    cwd = std::env::current_dir()?;
                    cwd.as_path()
                }
            };
            let branch = branch
                .ok_or("--branch BRANCH is required; pass an exact local branch name")?;
            let (grant, removed) =
                worker_commit_policy::disable(state_dir, worktree_root, branch)?;
            if json {
                Ok((
                    0,
                    serde_json::to_string(&serde_json::json!({
                        "enabled": false,
                        "removed": removed,
                        "worktree_root": grant.worktree_root,
                        "branch": grant.branch,
                        "policy_path": policy_file,
                    }))?,
                ))
            } else if removed {
                Ok((
                    0,
                    format!(
                        "Worker-commit policy is off for {} ({}).",
                        grant.worktree_root, grant.branch
                    ),
                ))
            } else {
                Ok((
                    0,
                    format!(
                        "Worker-commit policy was already off for {} ({}).",
                        grant.worktree_root, grant.branch
                    ),
                ))
            }
        }
        "status" => Ok((0, worker_commit_status(state_dir, root, branch, json)?)),
        "request" => worker_commit_request(request_id, message, paths, json),
        _ => Err(
            "usage: langspan dispatch worker-commit enable|disable|status [--root DIR] [--branch BRANCH], or dispatch worker-commit request --request-id ID -m MESSAGE [-m MESSAGE]... [--path PATH]...\nRepeat -m or --message for each paragraph."
                .into(),
        ),
    }
}

fn worker_commit_request(
    request_id: Option<&str>,
    message: Option<&str>,
    paths: &[String],
    json: bool,
) -> Result<(u8, String), Error> {
    let request_id = request_id.ok_or("--request-id ID is required for worker-commit requests")?;
    let message = message.ok_or(
        "a commit message is required: use -m MESSAGE or --message MESSAGE for each paragraph",
    )?;
    let response = worker_commit_channel::request_from_env(request_id, message, paths)?;
    let code = response.exit_code();
    if json {
        return Ok((code, serde_json::to_string(&response)?));
    }
    let text = format_publish_response(&response);
    Ok((code, text))
}

fn format_publish_response(response: &worker_commit_publisher::PublishResponse) -> String {
    let mut lines = Vec::new();
    match response.status.as_str() {
        "committed" => {
            let sha = response.commit.as_deref().unwrap_or("?");
            let replayed = if response.replayed { " (replayed)" } else { "" };
            lines.push(format!(
                "Committed {sha}{replayed}: {}.",
                response.paths.join(", ")
            ));
        }
        "nothing_to_commit" => {
            lines.push("Nothing positively attributed to this worker to commit.".into());
        }
        "reconciliation_failed" => {
            if let Some(err) = &response.error {
                lines.push(err.clone());
            } else if let Some(sha) = &response.commit {
                lines.push(format!(
                    "Committed {sha}, but shared-index reconciliation failed."
                ));
            }
        }
        _ => {
            if let Some(err) = &response.error {
                lines.push(err.clone());
            } else {
                lines.push(format!(
                    "Worker commit {}: nothing was committed.",
                    response.status
                ));
            }
            for conflict in &response.conflicts {
                let who = if conflict.sessions.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", conflict.sessions.join(", "))
                };
                lines.push(format!(
                    "  {} ({}){who}: {}",
                    conflict.path, conflict.lines, conflict.reason
                ));
            }
        }
    }
    if !response.left.is_empty() {
        lines.push(format!("Left untouched: {}.", response.left.join(", ")));
    }
    lines.join("\n")
}

fn worker_commit_status(
    state_dir: &Path,
    root: Option<&Path>,
    branch: Option<&str>,
    json: bool,
) -> Result<String, Error> {
    if let (Some(worktree_root), Some(local_branch)) = (root, branch) {
        let canonical = worker_commit_policy::validate_worktree_root(worktree_root, true)?;
        let normalized = worker_commit_policy::normalize_local_branch(local_branch)?;
        let allowed =
            worker_commit_policy::is_worker_commit_allowed(state_dir, worktree_root, local_branch)?;
        let grants = worker_commit_policy::grants(state_dir)?;
        if json {
            return Ok(serde_json::to_string(&serde_json::json!({
                "allowed": allowed,
                "worktree_root": canonical,
                "branch": normalized,
                "grants": grants,
            }))?);
        }
        return Ok(format!(
            "Worker-commit policy is {} for {canonical} ({normalized}).",
            if allowed { "on" } else { "off" }
        ));
    }
    let root_filter = root
        .map(|path| worker_commit_policy::validate_worktree_root(path, false))
        .transpose()?;
    let branch_filter = branch
        .map(worker_commit_policy::normalize_local_branch)
        .transpose()?;
    let grants: Vec<_> = worker_commit_policy::grants(state_dir)?
        .into_iter()
        .filter(|grant| {
            root_filter
                .as_deref()
                .is_none_or(|wanted| grant.worktree_root == wanted)
                && branch_filter
                    .as_deref()
                    .is_none_or(|wanted| grant.branch == wanted)
        })
        .collect();
    if json {
        return Ok(serde_json::to_string(
            &serde_json::json!({"grants": grants}),
        )?);
    }
    if grants.is_empty() {
        return Ok("Worker-commit policy is off (0 grants).".into());
    }
    let mut lines = vec![format!(
        "Worker-commit policy has {} grant(s):",
        grants.len()
    )];
    for grant in grants {
        lines.push(format!("  {} ({})", grant.worktree_root, grant.branch));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
#[path = "../tests/properties/terminal/dispatch.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_recorded_before_0_29_is_skipped_and_the_rest_are_kept() {
        let state = std::env::temp_dir().join(format!("ls-started-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        local::private_directory(&state).unwrap();
        local::private_directory(&state.join(DIR)).unwrap();
        let line = |issue: u64, host: Option<&str>| {
            let mut record = serde_json::json!({"issue": issue, "attempt": 1, "model": "sonnet",
                "at_ms": 100, "log": "x.log"});
            if let Some(host) = host {
                record["host"] = serde_json::json!(host);
            }
            format!("{record}\n")
        };
        let file = [
            line(1, None),
            line(2, Some("claude-code")),
            line(3, Some("codex")),
        ]
        .concat();
        local::replace_private(&state.join(DIR), RECORDS, file.as_bytes()).unwrap();
        let kept = records(&state).unwrap();
        assert_eq!(
            kept.iter().map(|r| (r.issue, r.host)).collect::<Vec<_>>(),
            [(2, Host::ClaudeCode), (3, Host::Codex)]
        );
        let path = state.join(DIR).join(RECORDS);
        let warning = skipped_before_0_29(&path, 1);
        assert!(
            warning.contains(&path.display().to_string()) && !warning.contains("state directory"),
            "{warning}"
        );
        local::replace_private(&state.join(DIR), RECORDS, b"not json\n").unwrap();
        let error = records(&state).unwrap_err().to_string();
        assert!(error.contains("a line is not a start record"), "{error}");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_start_record_from_a_newer_build_is_refused_naming_the_file() {
        let state = std::env::temp_dir().join(format!("ls-started-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        local::private_directory(&state).unwrap();
        local::private_directory(&state.join(DIR)).unwrap();
        let path = state.join(DIR).join(RECORDS).display().to_string();
        for (line, unknown) in [
            (
                r#"{"host":"claude-code","issue":1,"attempt":1,"model":"m","at_ms":1,"log":"x","from_the_future":1}"#,
                "from_the_future",
            ),
            (
                r#"{"host":"future-host","issue":1,"attempt":1,"model":"m","at_ms":1,"log":"x"}"#,
                "future-host",
            ),
        ] {
            local::replace_private(&state.join(DIR), RECORDS, format!("{line}\n").as_bytes())
                .unwrap();
            assert_eq!(
                records(&state).unwrap_err().to_string(),
                format!(
                    "{path} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {path} aside"
                )
            );
        }
        std::fs::remove_dir_all(state).unwrap();
    }

    fn issue(labels: &[&str], title: &str) -> Issue {
        Issue::new(labels.iter().map(|l| (*l).to_owned()).collect(), title, "")
    }

    fn entry(issue: u64, needs: &[u64]) -> Entry {
        Entry {
            issue,
            needs: needs.to_vec(),
        }
    }

    struct World {
        queue: Vec<Entry>,
        open: BTreeMap<u64, Issue>,
        landed: BTreeSet<u64>,
        parked: BTreeSet<u64>,
        mix: [u64; 3],
        working: Vec<Option<u64>>,
        attempts: BTreeMap<u64, u32>,
        max: usize,
        per_area: Option<u64>,
        models: Models,
    }

    impl World {
        fn new(open: &[(u64, Issue)]) -> Self {
            Self {
                queue: open.iter().map(|(n, _)| entry(*n, &[])).collect(),
                open: open.iter().cloned().collect(),
                landed: BTreeSet::new(),
                parked: BTreeSet::new(),
                mix: [70, 20, 10],
                working: Vec::new(),
                attempts: BTreeMap::new(),
                max: 10,
                per_area: None,
                models: Models {
                    host: Host::ClaudeCode,
                    model: "sonnet".into(),
                    strong: "opus".into(),
                },
            }
        }

        fn choose(&self) -> Vec<(u64, Result<Pick, String>)> {
            choose(&Input {
                queue: &self.queue,
                open: &self.open,
                landed: &self.landed,
                parked: &self.parked,
                working: &self.working,
                attempts: &self.attempts,
                max: self.max,
                mix: self.mix,
                per_area: self.per_area,
                models: &self.models,
            })
        }

        fn started(&self) -> Vec<u64> {
            self.choose()
                .into_iter()
                .filter_map(|(n, v)| v.ok().map(|_| n))
                .collect()
        }
    }

    #[test]
    fn an_issue_is_classed_by_its_labels_then_its_title() {
        assert_eq!(issue(&["bug"], "Add a test").class, Class::Bug);
        assert_eq!(issue(&["type: enabler"], "Add x").class, Class::Enabler);
        assert_eq!(issue(&["type: story"], "Flaky tests").class, Class::Feature);
        assert_eq!(issue(&[], "CI: cache the build").class, Class::Enabler);
        assert_eq!(
            issue(&[], "Testing grounds").class,
            Class::Feature,
            "whole words only"
        );
        assert!(issue(&[], "Epic: landing").epic);
        assert!(issue(&["type: epic"], "Landing").epic);
        assert!(!issue(&[], "Epicycles").epic);
    }

    #[test]
    fn slots_order_and_holds_decide_what_starts() {
        let mut world = World::new(&[
            (1, issue(&[], "one")),
            (2, issue(&["blocked"], "two")),
            (3, issue(&[], "Epic: three")),
            (4, issue(&[], "four")),
            (5, issue(&[], "five")),
        ]);
        world.queue.insert(0, entry(9, &[]));
        world.working = vec![Some(4), None];
        world.max = 4;
        let verdicts = world.choose();
        assert_eq!(world.started(), [1, 5], "two free slots, in queue order");
        let why = |n: u64| {
            verdicts
                .iter()
                .find(|(m, _)| *m == n)
                .and_then(|(_, v)| v.as_ref().err())
                .map(String::as_str)
        };
        assert_eq!(why(9), Some("not open"), "a closed or unknown issue");
        assert_eq!(why(2), Some("labeled blocked"));
        assert!(why(3).is_some_and(|w| w.contains("epic")));
        assert_eq!(why(4), Some("an agent is working on it"));
        world.max = 2;
        assert!(
            world.choose().is_empty(),
            "no free slot, nothing is looked at"
        );
    }

    #[test]
    fn an_issue_waits_for_open_needs_unless_they_landed() {
        let mut world = World::new(&[(1, issue(&[], "one")), (2, issue(&[], "two"))]);
        world.queue = vec![entry(2, &[1, 7]), entry(1, &[])];
        assert_eq!(
            world.choose()[0].1,
            Err("waits for #1".into()),
            "7 is closed"
        );
        world.landed.insert(1);
        assert_eq!(world.started(), [2, 1]);
    }

    #[test]
    fn dispatch_rounds_reservations_to_the_slot_count() {
        let mut world = World::new(&[
            (1, issue(&[], "")),
            (2, issue(&[], "")),
            (3, issue(&[], "")),
            (4, issue(&[], "")),
            (5, issue(&["bug"], "")),
            (6, issue(&["bug"], "")),
            (7, issue(&["type: enabler"], "")),
            (8, issue(&["type: enabler"], "")),
        ]);
        for (mix, slots, expected) in [
            ([20, 40, 40], 1, [0, 1, 0]),
            ([20, 40, 40], 2, [0, 1, 1]),
            ([20, 40, 40], 3, [1, 1, 1]),
            ([20, 40, 40], 4, [1, 2, 1]),
            ([40, 40, 20], 1, [0, 1, 0]),
            ([40, 20, 40], 1, [0, 0, 1]),
        ] {
            world.mix = mix;
            world.max = slots;
            for _ in 0..2 {
                let starts = world.started();
                let counts = [Class::Feature, Class::Bug, Class::Enabler].map(|class| {
                    starts
                        .iter()
                        .filter(|n| world.open[n].class == class)
                        .count()
                });
                assert_eq!(starts.len(), slots);
                assert_eq!(counts, expected, "{slots} slots, mix {mix:?}");
                world.queue.reverse();
            }
        }
    }

    #[test]
    fn dispatch_explains_a_zero_slot_reservation() {
        let mut world = World::new(&[
            (1, issue(&[], "")),
            (2, issue(&["bug"], "")),
            (3, issue(&["type: enabler"], "")),
        ]);
        world.mix = [20, 40, 40];
        for slots in [1, 2] {
            world.max = slots;
            assert_eq!(
                world.choose()[0],
                (1, Err("no slots reserved for its class".into()))
            );
        }
    }

    #[test]
    fn dispatch_reclaims_a_lent_slot_when_a_running_agent_finishes() {
        let mut world = World::new(&[
            (1, issue(&[], "")),
            (2, issue(&[], "")),
            (3, issue(&[], "")),
            (4, issue(&[], "")),
            (5, issue(&["bug"], "")),
        ]);
        world.mix = [20, 40, 40];
        world.max = 3;
        world.parked.insert(5);
        let borrowed = world.started();
        assert_eq!(borrowed, [1, 2, 3]);
        world.working = borrowed.into_iter().map(Some).collect();
        world.parked.remove(&5);
        assert!(world.choose().is_empty());

        world.open.remove(&3);
        world.working.retain(|issue| *issue != Some(3));
        assert_eq!(world.started(), [5]);
        let verdicts = world.choose();
        assert_eq!(
            verdicts[3],
            (
                4,
                Err("2 agents of its class already work, above its share of 1".into())
            )
        );
    }

    #[test]
    fn dispatch_reserves_the_last_slot_for_a_ready_retry() {
        let mut world = World::new(&[
            (1, issue(&["area: A"], "")),
            (2, issue(&["bug"], "")),
            (3, issue(&["type: enabler"], "")),
            (4, issue(&["area: A", "bug"], "")),
            (5, issue(&["needs-owner", "bug"], "")),
            (6, issue(&["bug"], "")),
            (7, issue(&[], "")),
            (8, issue(&["bug", "model: haiku"], "")),
        ]);
        world.mix = [20, 40, 40];
        world.max = 4;
        world.per_area = Some(1);
        world.working = vec![Some(1), Some(2), Some(3)];
        world.queue[5].needs.push(4);
        world.attempts.insert(8, 1);
        let verdicts = world.choose();
        let result = |n| &verdicts.iter().find(|(issue, _)| *issue == n).unwrap().1;
        assert_eq!(
            result(4).as_ref().err().map(String::as_str),
            Some("area: A has 1 agent(s) working, its limit")
        );
        assert_eq!(
            result(5).as_ref().err().map(String::as_str),
            Some("labeled needs-owner")
        );
        assert_eq!(
            result(6).as_ref().err().map(String::as_str),
            Some("waits for #4")
        );
        assert_eq!(
            result(7).as_ref().err().map(String::as_str),
            Some("1 agent(s) of its class already work, its share")
        );
        let retry = result(8).as_ref().unwrap();
        assert_eq!(
            (retry.attempt, retry.model.as_str(), retry.effort),
            (2, "opus", "high")
        );
    }

    #[test]
    fn dispatch_lends_idle_slots_to_the_underrepresented_ready_class() {
        for other in ["bug", "type: enabler"] {
            let mut world = World::new(&[
                (1, issue(&[], "")),
                (2, issue(&[], "")),
                (3, issue(&[], "")),
                (4, issue(&[], "")),
                (5, issue(&[other], "")),
                (6, issue(&[other], "")),
                (7, issue(&[other], "")),
            ]);
            world.mix = [20, 40, 40];
            world.max = 4;
            assert_eq!(world.started(), [1, 5, 6, 7], "{other}");
        }
    }

    #[test]
    fn dispatch_lends_idle_reservations_to_each_ready_class() {
        for label in ["type: story", "bug", "type: enabler"] {
            let mut world = World::new(&[
                (1, issue(&["bug", "blocked"], "")),
                (2, issue(&["type: enabler", "needs-owner"], "")),
                (3, issue(&["bug"], "")),
                (4, issue(&["type: enabler"], "")),
                (5, issue(&[label], "")),
                (6, issue(&[label], "")),
                (7, issue(&[label], "")),
                (8, issue(&[label], "")),
            ]);
            world.mix = [20, 40, 40];
            world.max = 4;
            world.parked.insert(3);
            world.queue[3].needs.push(1);
            assert_eq!(world.started(), [5, 6, 7, 8], "{label}");
            world.mix = [100, 0, 0];
            assert_eq!(world.started(), [5, 6, 7, 8], "{label} alone");
        }
    }

    #[test]
    fn the_area_limit_also_applies_when_classes_borrow_slots() {
        let mut world = World::new(&[
            (1, issue(&["area: A"], "one")),
            (2, issue(&["area: A"], "two")),
            (3, issue(&["bug"], "three")),
            (4, issue(&["bug"], "four")),
            (5, issue(&["bug"], "five")),
            (6, issue(&[], "Lint the docs")),
            (7, issue(&[], "Ratchet the size")),
            (8, issue(&[], "eight")),
        ]);
        assert_eq!(
            world.started(),
            [1, 2, 3, 4, 5, 6, 7, 8],
            "all eight ready issues fit"
        );
        world.per_area = Some(1);
        assert_eq!(world.started(), [1, 3, 4, 5, 6, 7, 8]);
        world.max = 4;
        assert_eq!(
            world.started(),
            [1, 3, 4, 8],
            "the next bug borrows the unused feature slot"
        );
    }

    #[test]
    fn a_retry_gets_the_strong_model_and_a_landed_one_waits() {
        let mut world = World::new(&[
            (1, issue(&[], "one")),
            (2, issue(&["model: haiku"], "two")),
            (3, issue(&["security"], "three")),
            (4, issue(&["bug", "P1"], "four")),
            (5, issue(&["size: L"], "five")),
            (6, issue(&["model: haiku"], "six")),
            (7, issue(&[], "seven")),
        ]);
        world.attempts = BTreeMap::from([(6, 1), (7, 2)]);
        world.landed.insert(7);
        let verdicts = world.choose();
        let picks: Vec<(u64, &str, &str, u32)> = verdicts
            .iter()
            .filter_map(|(_, v)| {
                v.as_ref()
                    .ok()
                    .map(|p| (p.issue, p.model.as_str(), p.effort, p.attempt))
            })
            .collect();
        assert_eq!(
            picks,
            [
                (1, "sonnet", "medium", 1),
                (2, "haiku", "medium", 1),
                (3, "opus", "high", 1),
                (4, "opus", "high", 1),
                (5, "opus", "high", 1),
                (6, "opus", "high", 2),
            ]
        );
        let seven = verdicts.into_iter().find(|(n, _)| *n == 7).map(|(_, v)| v);
        assert_eq!(
            seven,
            Some(Err("landed; waits for the issue to close".into()))
        );
    }

    #[test]
    fn the_queue_file_lists_issues_and_their_needs() {
        let text = "# a comment\n826 -\n829\n882 881,880\n\n826 -\n";
        let got: Vec<(u64, Vec<u64>)> = parse_queue(text)
            .unwrap()
            .into_iter()
            .map(|e| (e.issue, e.needs))
            .collect();
        assert_eq!(
            got,
            [(826, vec![]), (829, vec![]), (882, vec![881, 880])],
            "a repeat is kept once"
        );
        for bad in ["x -", "1 2,y", "0"] {
            let error = parse_queue(bad).unwrap_err().to_string();
            assert!(error.starts_with("queue line 1:"), "{bad}: {error}");
        }
    }

    #[test]
    fn the_retry_part_of_the_template_is_given_only_on_a_retry() {
        let template =
            "Resolve #{issue} in {repo}.\n<!-- retry -->\nAttempt {attempt}; read {log}.\n";
        let pick = |attempt| Pick {
            host: Host::ClaudeCode,
            issue: 7,
            attempt,
            model: "m".into(),
            effort: "medium",
        };
        assert_eq!(
            render(template, &pick(1), "o/r", ""),
            "Resolve #7 in o/r.\n"
        );
        let ours = include_str!("../.langspan/dispatch.md");
        let (first, retry) = (
            render(ours, &pick(1), "o/r", ""),
            render(ours, &pick(2), "o/r", "/l"),
        );
        assert!(first.starts_with("Resolve issue #7 in o/r") && !first.contains("session 2"));
        assert!(retry.starts_with(&first) && retry.contains("session 2") && retry.contains("(/l)"));
        assert!(
            !retry.contains('{') && !retry.contains(RETRY_MARKER),
            "{retry}"
        );
        assert_eq!(
            render(template, &pick(2), "o/r", "/s/7-1.log"),
            "Resolve #7 in o/r.\nAttempt 2; read /s/7-1.log.\n"
        );
    }

    #[test]
    fn refill_takes_the_highest_ranked_issues_not_queued_or_held() {
        let open: BTreeMap<u64, Issue> = [
            (1, issue(&["roadmap"], "one")),
            (2, issue(&["P1", "bug"], "two")),
            (3, issue(&["P1", "needs-owner"], "three")),
            (4, issue(&["moscow: must"], "Epic: four")),
            (5, issue(&["roadmap"], "five")),
            (6, issue(&["P2"], "six")),
        ]
        .into_iter()
        .collect();
        let present = BTreeSet::from([6]);
        assert_eq!(refill(&open, &present, 2), [2, 1]);
        assert_eq!(refill(&open, &present, 9), [2, 1, 5]);
    }

    #[test]
    fn codex_selection_applies_to_initial_retry_and_promotion_fix_attempts() {
        let mut world = World::new(&[
            (1, issue(&[], "Add endpoint")),
            (2, issue(&["model: opus"], "Retry after earlier attempt")),
            (3, issue(&["bug", "P1"], "Fix failed promotion on trunk")),
        ]);
        world.models = Host::Codex
            .models(Some("codex-base".into()), Some("codex-strong".into()))
            .unwrap();
        world.attempts = BTreeMap::from([(2, 1)]);
        let verdicts = world.choose();
        let picks: Vec<(Host, u64, &str, &str, u32)> = verdicts
            .iter()
            .filter_map(|(_, v)| {
                v.as_ref()
                    .ok()
                    .map(|p| (p.host, p.issue, p.model.as_str(), p.effort, p.attempt))
            })
            .collect();
        assert_eq!(
            picks,
            [
                (Host::Codex, 1, "codex-base", "medium", 1),
                (Host::Codex, 2, "codex-strong", "high", 2),
                (Host::Codex, 3, "codex-strong", "high", 1),
            ]
        );
    }
}
