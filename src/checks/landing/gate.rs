//! `langspan land COMMIT...` (issue #725, ADR 0054): put a session's own
//! commits on the repository's integration branch, gated by the check the
//! repository declares once in `.langspan/land.json`.
//!
//! The commits are cherry-picked in the object database onto the newest
//! integration branch (`integrate::pick`), and that chain goes through the
//! same landing as `land --rebase --check-again`: the coordinator's push
//! turn, a fetch once the turn is held, the gate run on exactly the result
//! in a checkout of its own, a fast-forward push that is never forced, and
//! another round when the branch moved. The shared checkout is not touched.
//!
//! Landings go in batches (`batch`, issue #886): each is recorded, and the
//! landing that holds the turn gates every recorded one together, splitting
//! the batch in halves when that fails, so one gate run serves many.
//!
//! The gate is read from the integration branch as fetched, never from the
//! commits being landed, so a commit cannot change the gate it lands under.
//! Its output goes to a log in the state directory, not to the caller.

pub use super::ready::{handed_off, land_ready};
pub use super::submission::{resume as resume_submission, submit};
use super::{Check, Landed, MAX_CHECK_TIMEOUT_S, Target};
use crate::checks::integrate::{
    self, Shape,
    pick::{self, Picked},
};
use crate::git::landing_policy::{CONFIG_LIMIT, CONFIG_PATH, File};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const DEFAULT_TIMEOUT_S: u64 = 1800;
/// Bounds on the gate command: words, and bytes in each.
const MAX_WORDS: usize = 64;
const MAX_WORD_BYTES: usize = 4096;
/// Reading the configuration, fetching and replaying, before the turn.
const BUDGET: Duration = Duration::from_secs(120);
/// GitHub's closing keywords: the word before `#N` that says a commit
/// finishes issue N. "Part of #N" names none.
const CLOSING: &[&str] = &[
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];
/// Issues closed after one landing, at most, and the time each may take.
const MAX_ISSUES: usize = 16;
const CLOSE_LIMIT: Duration = Duration::from_secs(60);
/// The largest reflog or `git cherry` listing read for the unlanded commits.
pub(super) const UNLANDED_LIMIT: usize = 4 * 1024 * 1024;

/// A repository's landing gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Config {
    /// The integration branch commits land on.
    pub onto: String,
    pub remote: String,
    /// The command run on the result, without a shell.
    pub gate: Vec<String>,
    pub timeout_s: u64,
    /// Run once a landing is pushed, for each issue its commits fix, with
    /// `{issue}` and `{commit}` in its words replaced, without a shell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_issue: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue_ci: Option<Vec<String>>,
    /// Asks for promotion, which LangSpan no longer does: a landing refuses.
    #[serde(skip)]
    pub promote: bool,
    /// The repository file, read from the integration branch, that lists
    /// the flaky tests a landing may fail (`quarantine`, issue #1134).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quarantine: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignored: Vec<String>,
    #[serde(skip)]
    pub(crate) ignored_warning: Option<String>,
}

/// Whether `words` is a command within the bounds the configuration allows.
fn bounded(words: &[String]) -> bool {
    words.first().is_some_and(|word| !word.is_empty())
        && words.len() <= MAX_WORDS
        && words
            .iter()
            .all(|word| word.len() <= MAX_WORD_BYTES && !word.contains('\0'))
}

/// Add the issues `message` says it fixes (`Fixes #12`, in any case) to
/// `issues`. Only digits are taken from the message, which is data.
pub(crate) fn fixed_issues(message: &str, issues: &mut std::collections::BTreeSet<u64>) {
    let words: Vec<&str> = message.split_whitespace().collect();
    for pair in words.windows(2) {
        let [keyword, number] = pair else { continue };
        let keyword = keyword
            .trim_start_matches(|c: char| !c.is_ascii_alphabetic())
            .trim_end_matches(':')
            .to_ascii_lowercase();
        let Some(digits) = number.strip_prefix('#') else {
            continue;
        };
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let rest = digits.get(end..).unwrap_or_default();
        if CLOSING.contains(&keyword.as_str())
            && rest.chars().all(|c| ",.;:)".contains(c))
            && let Some(issue) = digits.get(..end).and_then(|n| n.parse().ok())
        {
            issues.insert(issue);
        }
    }
}

/// Parse and bound `.langspan/land.json`. A key near a known one is refused
/// as misspelt; any other unknown key is ignored with a warning.
pub(crate) fn parse(bytes: &[u8]) -> Result<Config, crate::Error> {
    config(File::parse(bytes)?)
}

fn config(file: File) -> Result<Config, crate::Error> {
    let bad = |why: String| format!("{CONFIG_PATH} {why}");
    let remote = file.remote().to_owned();
    let (ignored, ignored_warning) = (file.ignored(), file.ignored_warning());
    integrate::revision(&file.onto).map_err(|e| bad(format!("names onto {e}")))?;
    integrate::revision(&remote).map_err(|e| bad(format!("names remote {e}")))?;
    if file.gate.first().is_none_or(String::is_empty) {
        return Err(bad("has no gate: give the command to run, as a list of words".into()).into());
    }
    let too_large =
        format!("more than {MAX_WORDS} words, a word over {MAX_WORD_BYTES} bytes or a NUL byte");
    if !bounded(&file.gate) {
        return Err(bad(format!("has a gate of {too_large}")).into());
    }
    if let Some(close) = &file.close_issue
        && (!bounded(close) || !close.iter().any(|word| word.contains("{issue}")))
    {
        return Err(bad(format!(
            "has a close_issue that is empty, has {too_large}, or has no {{issue}} in its words"
        ))
        .into());
    }
    if let Some(ci) = &file.issue_ci
        && (!bounded(ci) || !ci.iter().any(|word| word.contains("{commit}")))
    {
        return Err(bad("has an invalid issue_ci command or lacks {commit}".into()).into());
    }
    let timeout_s = file.timeout_s.unwrap_or(DEFAULT_TIMEOUT_S);
    if !(1..=MAX_CHECK_TIMEOUT_S).contains(&timeout_s) {
        return Err(bad(format!(
            "has timeout_s {timeout_s}; give 1 to {MAX_CHECK_TIMEOUT_S}"
        ))
        .into());
    }
    if let Some(path) = &file.quarantine
        && (path.is_empty()
            || path.len() > MAX_WORD_BYTES
            || path.starts_with('/')
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == ".."))
    {
        return Err(bad(format!(
            "has quarantine {path:?}; give a path in the repository, such as \".langspan/quarantine.json\""
        ))
        .into());
    }
    Ok(Config {
        onto: file.onto,
        remote,
        gate: file.gate,
        timeout_s,
        close_issue: file.close_issue,
        issue_ci: file.issue_ci,
        promote: file.promote.unwrap_or(false),
        quarantine: file.quarantine,
        ignored,
        ignored_warning,
    })
}

/// The issues the messages of `commits` say they fix, read before the turn
/// so that an unreadable one stops the landing rather than going unclosed.
#[derive(Clone, Default)]
struct Issues {
    fixed: BTreeSet<u64>,
    deferred: BTreeSet<u64>,
}

fn issues_fixed(
    root: &Path,
    commits: &[String],
    deadline: Instant,
) -> Result<Issues, crate::Error> {
    let mut issues = Issues::default();
    for commit in commits {
        let message = crate::git::output(
            root,
            &[
                "-c",
                "trailer.closes-after-green.key=Closes-after-green",
                "log",
                "-1",
                "--format=%B%x00%(trailers:key=Closes-after-green,valueonly)",
                commit,
                "--",
            ],
            deadline,
            CONFIG_LIMIT,
        )?;
        let message = String::from_utf8_lossy(&message);
        let (body, trailers) = message
            .split_once('\0')
            .ok_or("missing issue trailer field")?;
        fixed_issues(body, &mut issues.fixed);
        for line in trailers.lines() {
            if let Some(digits) = line.trim().strip_prefix('#')
                && digits.bytes().all(|b| b.is_ascii_digit())
                && let Ok(issue) = digits.parse::<u64>()
            {
                issues.deferred.insert(issue);
            }
        }
    }
    Ok(issues)
}

/// The commits `session` made with `commit --mine` on `HEAD` whose change
/// `base` lacks, oldest first. The branch's reflog names the session that
/// made each one; `git cherry` leaves out one whose change already has an
/// equivalent on `base`, such as a copy an earlier landing made.
fn unlanded(
    root: &Path,
    base: &str,
    session: &str,
    deadline: Instant,
) -> Result<Vec<String>, crate::Error> {
    let mine = format!(
        "--grep-reflog={}",
        crate::ownership::commit::mine_reflog(session)
    );
    let shared = format!(
        "--grep-reflog={}",
        crate::ownership::commit::shared_reflog(session)
    );
    let args = [
        "log",
        "--walk-reflogs",
        "--fixed-strings",
        &mine,
        &shared,
        "--format=%H %gs",
        "HEAD",
        "--",
    ];
    let made = crate::git::output(root, &args, deadline, UNLANDED_LIMIT)?;
    let made = String::from_utf8_lossy(&made);
    let made: std::collections::BTreeSet<&str> = made
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, message)| {
            crate::ownership::commit::mine_session_from_reflog(message) == Some(session)
                || *message == crate::ownership::commit::shared_reflog(session)
        })
        .map(|(commit, _)| commit)
        .collect();
    if made.is_empty() {
        return Ok(Vec::new());
    }
    let cherry = crate::git::output(root, &["cherry", base, "HEAD"], deadline, UNLANDED_LIMIT)?;
    Ok(String::from_utf8_lossy(&cherry)
        .lines()
        .filter_map(|line| line.strip_prefix("+ "))
        .filter(|commit| made.contains(commit))
        .map(str::to_owned)
        .collect())
}

/// Run `command` for each of `issues` in `root`, its output added to `log`:
/// the issues it closed, and those it did not.
fn close_issues(
    root: &Path,
    command: &[String],
    issues: &[u64],
    commit: &str,
    log: &Path,
) -> (Vec<u64>, Vec<u64>) {
    let mut closed = Vec::new();
    let mut not_closed = Vec::new();
    let sink = append_log(log);
    for (at, issue) in issues.iter().enumerate() {
        let argv: Vec<String> = command
            .iter()
            .map(|word| {
                word.replace("{issue}", &issue.to_string())
                    .replace("{commit}", commit)
            })
            .collect();
        let ran = match &sink {
            Ok(file) if at < MAX_ISSUES => {
                integrate::run_command_logged(root, &argv, CLOSE_LIMIT, file, &[]).ok()
            }
            _ => None,
        };
        match ran {
            Some((integrate::Ran::Exited(0), _)) => closed.push(*issue),
            _ => not_closed.push(*issue),
        }
    }
    (closed, not_closed)
}

fn append_log(log: &Path) -> Result<std::fs::File, crate::Error> {
    use std::io::{Seek, SeekFrom};
    let mut file = crate::fs::local::private_file(log, true)?;
    file.seek(SeekFrom::End(0))?;
    Ok(file)
}

fn issue_ci_green(root: &Path, words: &[String], base: &str, commit: &str, log: &Path) -> bool {
    let argv: Vec<_> = words
        .iter()
        .map(|word| word.replace("{commit}", commit).replace("{base}", base))
        .collect();
    let limit = Duration::from_secs(2 * 60 * 60);
    let run = append_log(log)
        .and_then(|file| integrate::run_command_logged(root, &argv, limit, &file, &[]));
    matches!(run, Ok((integrate::Ran::Exited(0), _)))
}

/// The configuration as committed at `revision`.
pub(crate) fn read(root: &Path, revision: &str, deadline: Instant) -> Result<Config, crate::Error> {
    config(File::read(root, revision, deadline)?)
}

pub(super) fn recorded_command(
    root: &Path,
    merged: &integrate::Merged,
    check: &Check,
) -> Result<String, crate::Error> {
    let command = super::command_line(&check.argv);
    if !check.baseline {
        return Ok(command);
    }
    let base = merged.inputs.first().ok_or("landing has no policy base")?;
    Ok(format!(
        "{command} # policy-tree {}",
        super::checkout::policy_tree(root, base)?
    ))
}

/// The check that lands `merged` onto `tip`, unless that would turn
/// promotion on.
pub(super) fn for_attempt(
    root: &Path,
    tip: &str,
    merged: &str,
    check: Option<&Check>,
) -> Result<Option<Check>, crate::Error> {
    refuse_turning_on(root, tip, merged)?;
    check
        .filter(|c| c.baseline)
        .map(|c| at_base(root, tip, c))
        .transpose()
}

pub(super) fn current_proof(
    state: &Path,
    root: &Path,
    target: &Target,
    merged: &integrate::Merged,
    policy: Option<&Check>,
) -> Result<(String, Option<langspan_core::CheckRecord>), crate::Error> {
    let (why, record) = super::readiness(state, target, &merged.tree)?;
    let Some(check) = policy else {
        return Ok((why, record));
    };
    let command = recorded_command(root, merged, check)?;
    Ok((
        why,
        record.filter(|r| r.command == command && r.inputs.first() == merged.inputs.first()),
    ))
}

pub(super) fn at_base(root: &Path, base: &str, check: &Check) -> Result<Check, crate::Error> {
    let config = read(root, base, Instant::now() + BUDGET)?;
    Ok(Check {
        argv: config.gate,
        timeout_s: config.timeout_s,
        ..check.clone()
    })
}

/// A gated landing's result, with what it ran.
#[derive(Debug, Clone, Serialize)]
pub struct GatedLanding {
    pub config: Config,
    /// How many of the named commits have a change the branch lacks.
    pub commits: usize,
    /// The commits landed or tried: those named, or else the session's
    /// unlanded ones.
    pub picked: Vec<String>,
    /// The gate's output from its last run, and `close_issue`'s after it.
    pub log: PathBuf,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub first_errors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quarantined: Vec<String>,
    pub landing: Landed,
    /// The issues the landed commits fix that `close_issue` closed, and
    /// those it failed to close or was not run for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_closed: Vec<u64>,
}

/// The top of the checkout at `root` and the ID of the workspace `state`
/// registers there.
pub(super) fn registered(
    state: &langspan_core::State,
    root: &Path,
    deadline: Instant,
) -> Result<(PathBuf, String), crate::Error> {
    let top = crate::git::output(root, &["rev-parse", "--show-toplevel"], deadline, 4096)?;
    let root = std::fs::canonicalize(String::from_utf8_lossy(&top).trim())?;
    let workspace_id = state
        .workspaces()
        .values()
        .find(|workspace| std::fs::canonicalize(&workspace.root).ok().as_ref() == Some(&root))
        .map(|workspace| workspace.workspace_id.clone())
        .ok_or_else(|| {
            format!(
                "{} is not a registered workspace; run from the checkout's top, or add it with `langspan workspace add`",
                root.display()
            )
        })?;
    Ok((root, workspace_id))
}

/// The commits `commits` build on that the integration branch, as last
/// fetched, has no copy of and that are not named, oldest first, as
/// `SHORT SUBJECT` with the session whose `commit --mine` or `commit
/// --shared` made each, when the checkout's reflog names one: the landing
/// leaves their changes out.
pub fn unnamed_parents(
    state_dir: &Path,
    root: &Path,
    commits: &[String],
) -> Result<Vec<(String, Option<String>)>, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    let local = read(root, "HEAD", deadline)?;
    let tracking = format!("refs/remotes/{}/{}", local.remote, local.onto);
    let Ok(base) = crate::git::output(root, &["rev-parse", "--verify", &tracking], deadline, 128)
    else {
        return Ok(Vec::new());
    };
    let base = String::from_utf8(base)?.trim().to_owned();
    let full = |commit: &str| -> Result<String, crate::Error> {
        let spec = format!("{commit}^{{commit}}");
        let bytes = crate::git::output(root, &["rev-parse", "--verify", &spec], deadline, 128)?;
        Ok(String::from_utf8(bytes)?.trim().to_owned())
    };
    let named: Vec<String> = commits.iter().map(|c| full(c)).collect::<Result<_, _>>()?;
    let mut missing: Vec<String> = Vec::new();
    for commit in &named {
        let listed = crate::git::output(root, &["cherry", &base, commit], deadline, 1 << 20)?;
        let text = String::from_utf8(listed)?;
        if !text.lines().any(|line| line == format!("+ {commit}")) {
            continue;
        }
        missing.extend(
            text.lines()
                .filter_map(|line| line.strip_prefix("+ "))
                .filter(|sha| !named.iter().any(|n| n == sha))
                .map(str::to_owned),
        );
    }
    let mut seen = std::collections::BTreeSet::new();
    missing.retain(|sha| seen.insert(sha.clone()));
    if !missing.is_empty() {
        let queued = queued_to_land(state_dir, root, deadline);
        missing.retain(|sha| !queued.iter().any(|q| full(q).is_ok_and(|q| &q == sha)));
    }
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    let args = ["log", "--walk-reflogs", "--format=%H %gs", "HEAD", "--"];
    let moves = crate::git::output(root, &args, deadline, UNLANDED_LIMIT).unwrap_or_default();
    let moves = String::from_utf8_lossy(&moves);
    let shared = crate::ownership::commit::shared_reflog("");
    let maker = |sha: &str| {
        moves
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(commit, _)| *commit == sha)
            .find_map(|(_, message)| {
                crate::ownership::commit::mine_session_from_reflog(message)
                    .or_else(|| message.strip_prefix(shared.as_str()))
                    .map(str::to_owned)
            })
    };
    missing
        .iter()
        .map(|sha| {
            let line =
                crate::git::output(root, &["log", "-1", "--format=%h %s", sha], deadline, 4096)?;
            Ok((String::from_utf8(line)?.trim().to_owned(), maker(sha)))
        })
        .collect()
}

/// The commits landings of the workspace at `root` wait to land: in the
/// batch queue for the push turn. A commit there is not left out (issue
/// #1884).
pub(super) fn queued_to_land(state_dir: &Path, root: &Path, deadline: Instant) -> Vec<String> {
    if let Ok((state, _)) = crate::ipc::client::status_from(state_dir, &["workspaces"])
        && let Ok((_, workspace)) = registered(&state, root, deadline)
    {
        return super::batch::queued_commits(state_dir, &workspace);
    }
    Vec::new()
}

/// Refuse when `config` still asks for promotion: the branch it names was a
/// step on the way to another, so a push there alone is not what it says.
pub(super) fn refuse_promotion(config: &Config) -> Result<(), crate::Error> {
    if config.promote {
        return Err(format!(
            "{CONFIG_PATH} sets \"promote\": true, but LangSpan no longer promotes an integration branch: set \"promote\" to false, name the branch to land on in \"onto\", commit it and land again; for a branch that takes only pull requests, use `langspan ship BRANCH COMMIT... --pr`; nothing was landed"
        )
        .into());
    }
    Ok(())
}

/// Refuse a landing of `merged` onto `tip` that would turn promotion on.
fn refuse_turning_on(root: &Path, tip: &str, merged: &str) -> Result<(), crate::Error> {
    let deadline = Instant::now() + super::GIT_BUDGET;
    match read(root, merged, deadline) {
        Ok(after) if after.promote && !read(root, tip, deadline).is_ok_and(|c| c.promote) => {
            refuse_promotion(&after)
        }
        _ => Ok(()),
    }
}

/// Refuse a submission of `commits` whose result would ask for promotion.
/// Only a checkout or a named commit that asks for it needs the look at the
/// branch: it may be stale, or the fix may be among `commits`. A conflict is
/// left for the landing to report.
pub(super) fn refuse_submission(
    root: &Path,
    local: &Config,
    commits: &[String],
    deadline: Instant,
) -> Result<(), crate::Error> {
    let asks = |commit: &String| read(root, commit, deadline).is_ok_and(|c| c.promote);
    if !local.promote && !commits.iter().any(asks) {
        return Ok(());
    }
    let base = integrate::remote_tip(root, &local.remote, &local.onto, deadline)?;
    let picks = pick::picks(root, commits, deadline)?;
    match pick::pick_onto(root, &base, &picks, deadline)? {
        Picked::Tip { tip, .. } => refuse_promotion(&read(root, &tip, deadline)?),
        Picked::Conflict { .. } => Ok(()),
    }
}

/// Land `commits`, oldest first, from the checkout at `root`.
pub fn land_commits(
    state_dir: &Path,
    root: &Path,
    request_id: &str,
    commits: &[String],
    sender: &crate::shell::sender::Sender,
    wait_s: u64,
) -> Result<GatedLanding, crate::Error> {
    let session_id = sender.session();
    let deadline = Instant::now() + BUDGET;
    let unlanded_of = match (commits.is_empty(), session_id) {
        (true, None) => {
            return Err(
                "name the commits to land, oldest first, or the session whose unlanded `commit --mine` commits to land (--session ID)"
                    .into(),
            );
        }
        (true, session) => session,
        (false, _) => None,
    };
    let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces"]).map_err(|e| {
        super::submission::Transient(format!(
            "no landing without the coordinator, which holds the push turn: {e}"
        ))
    })?;
    let (root, workspace_id) = registered(&state, root, deadline)?;
    let named = match unlanded_of {
        None => pick::picks(&root, commits, deadline)?,
        Some(_) => Vec::new(),
    };
    let local = read(&root, "HEAD", deadline)?;
    let base = integrate::remote_tip(&root, &local.remote, &local.onto, deadline)?;
    let config = Config {
        remote: local.remote.clone(),
        onto: local.onto.clone(),
        ..read(&root, &base, deadline)?
    };
    if let Some(warning) = &config.ignored_warning {
        crate::text::log_line::log_json(
            &serde_json::json!({"level": "warn", "message": format!("{warning} (read at {base})")}),
        );
    }
    let (commits, picks) = match unlanded_of {
        None => (commits.to_vec(), named),
        Some(session) => {
            let commits = unlanded(&root, &base, session, deadline)?;
            let picks = pick::picks(&root, &commits, deadline)?;
            (commits, picks)
        }
    };
    let commits = &commits;
    let issues = match config.close_issue {
        Some(_) => issues_fixed(&root, commits, deadline)?,
        None => Issues::default(),
    };
    let log = super::gate_log::latest(state_dir, &workspace_id);
    let done = |count, landing| GatedLanding {
        config: config.clone(),
        commits: count,
        picked: commits.clone(),
        log: super::gate_log::for_result(&log, &landing).unwrap_or_else(|| log.clone()),
        first_errors: Vec::new(),
        quarantined: Vec::new(),
        landing,
        closed: Vec::new(),
        not_closed: Vec::new(),
    };
    let count = match pick::pick_onto(&root, &base, &picks, deadline)? {
        Picked::Tip { tip, .. } if tip == base => {
            return Ok(done(
                0,
                Landed::NothingToLand {
                    target_oid: base,
                    attempts: Vec::new(),
                },
            ));
        }
        Picked::Tip { tip, count, .. } => {
            let after = read(&root, &tip, deadline);
            if config.promote || after.as_ref().is_ok_and(|after| after.promote) {
                refuse_promotion(&after?)?;
            }
            count
        }
        Picked::Conflict {
            commit,
            paths,
            files,
        } => {
            return Ok(done(
                0,
                Landed::NotCombinable {
                    target_oid: base,
                    branch: commit.clone(),
                    commit: Some(commit),
                    paths,
                    conflicts: files,
                    attempts: Vec::new(),
                },
            ));
        }
    };
    let (landing, closed, not_closed) = land_in_batch(
        state_dir,
        &root,
        &workspace_id,
        &local,
        &config,
        Batch {
            base: &base,
            commits,
            issues: &issues,
            log: &log,
        },
        session_id,
        wait_s,
        request_id,
    )?;
    let count = if matches!(landing, Landed::Busy { .. }) {
        0
    } else {
        count
    };
    let mut result = done(count, landing);
    if let Some(log) = super::gate_log::for_result(&log, &result.landing)
        && let Some(notes) =
            crate::fs::local::read_private(&log.with_extension("quarantine"), 1024 * 1024)?
    {
        result.quarantined = serde_json::from_slice(&notes)?;
    }
    if matches!(result.landing, Landed::CheckFailed { .. }) {
        result.first_errors = super::gate_log::failure_lines(&result.log)?;
    }
    (result.closed, result.not_closed) = (closed, not_closed);
    Ok(result)
}

/// The landing's own inputs to [`land_in_batch`].
struct Batch<'a> {
    base: &'a str,
    commits: &'a [String],
    issues: &'a Issues,
    log: &'a Path,
}

/// A batch's result for one landing: it, and the issues closed and not
/// closed for it.
type BatchEnd = (Landed, Vec<u64>, Vec<u64>);

/// Land this landing's commits in a batch (issue #886): recorded first,
/// then landed by whoever holds the turn next, with every other landing
/// waiting then. Returns how it ended and the issues closed or not closed.
#[allow(clippy::too_many_arguments)]
fn land_in_batch(
    state_dir: &Path,
    root: &Path,
    workspace_id: &str,
    local: &Config,
    config: &Config,
    batch: Batch,
    session_id: Option<&str>,
    wait_s: u64,
    request_id: &str,
) -> Result<BatchEnd, crate::Error> {
    let Batch {
        base,
        commits,
        issues,
        log,
    } = batch;
    let template = Target {
        workspace_id: workspace_id.to_owned(),
        remote: local.remote.clone(),
        onto: local.onto.clone(),
        name: "land-gate".into(),
        branches: Vec::new(),
        shape: Shape {
            rebase: true,
            adapt_renames: false,
        },
    };
    let check = Check {
        argv: config.gate.clone(),
        timeout_s: config.timeout_s,
        symbols: false,
        log: Some(log.to_path_buf()),
        baseline: true,
    };
    let key = super::batch::enqueue(state_dir, workspace_id, session_id, commits)?;
    let read_back = |done: &super::batch::Done| {
        let (state, _) = crate::ipc::client::status_from(state_dir, &["landings"])?;
        super::batch::read_back(&state, workspace_id, done)
    };
    if let Some(earlier) = super::batch::done(state_dir, workspace_id, &key) {
        return Ok((read_back(&earlier)?, Vec::new(), Vec::new()));
    }
    let batched = super::land_batched(
        state_dir,
        request_id,
        &Target {
            branches: vec![base.to_owned()],
            ..template.clone()
        },
        &check,
        session_id,
        wait_s,
        super::batch::RUNS,
        if super::submission::directory(state_dir, workspace_id, &key)
            .join("receipt.json")
            .try_exists()?
        {
            super::Waiter::Submitted
        } else {
            super::Waiter::Batched
        },
        |run| {
            if let Some(earlier) = super::batch::done(state_dir, workspace_id, &key) {
                return Ok((None, Some(earlier)));
            }
            let mut settled = Vec::new();
            for _ in 0..super::batch::BATCHES {
                let more = super::batch::settle(state_dir, root, &template, request_id, run)?;
                super::batch::report(state_dir, workspace_id, &more, &key, log);
                let found = more.iter().any(|(entry, _)| entry.key == key);
                settled.extend(more);
                if found {
                    break;
                }
            }
            Ok((Some(settled), None))
        },
    );
    let (settled, earlier) = match batched {
        Ok(Ok(settled)) => settled,
        Ok(Err(busy)) => {
            super::batch::leave(state_dir, workspace_id, &key);
            return Ok((busy, Vec::new(), Vec::new()));
        }
        Err(e) => {
            super::batch::leave(state_dir, workspace_id, &key);
            return Err(e);
        }
    };
    if let Some(earlier) = earlier {
        return Ok((read_back(&earlier)?, Vec::new(), Vec::new()));
    }
    let settled = settled.unwrap_or_default();
    let own = settled
        .iter()
        .find(|(entry, _)| entry.key == key)
        .map(|(_, landed)| landed.clone());
    let landing = own.ok_or(
        "this landing's record left the batch queue before a batch ran it; nothing of it was pushed by this run: land again",
    )?;
    let (closed, not_closed) = close_batch(root, config, &settled, &key, issues, log, base);
    Ok((landing, closed, not_closed))
}

fn issue_repository(root: &Path, remote: &str) -> Option<String> {
    let urls = crate::git::output(
        root,
        &["remote", "get-url", "--push", "--all", remote],
        Instant::now() + BUDGET,
        8192,
    )
    .ok()?;
    let mut urls = std::str::from_utf8(&urls).ok()?.lines();
    let repo = crate::git::github::repository(urls.next()?)?;
    urls.next().is_none().then_some(repo)
}

/// The holder closes what every landing of its batch fixes; returns what
/// the landing `key` fixes that was closed, and what was not.
fn close_batch(
    root: &Path,
    config: &Config,
    settled: &[(super::batch::Entry, Landed)],
    key: &str,
    issues: &Issues,
    log: &Path,
    base: &str,
) -> (Vec<u64>, Vec<u64>) {
    let (mut closed, mut not_closed) = (Vec::new(), Vec::new());
    let Some(command) = &config.close_issue else {
        return (closed, not_closed);
    };
    let needs_repo = command
        .iter()
        .chain(config.issue_ci.iter().flatten())
        .any(|word| word.contains("{repo}"));
    let repo = if needs_repo {
        issue_repository(root, &config.remote)
    } else {
        Some(String::new())
    };
    let bind = |words: &[String]| {
        words
            .iter()
            .map(|word| word.replace("{repo}", repo.as_deref().unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    let command = bind(command);
    let ci = config.issue_ci.as_deref().map(bind);
    let mut proofs = BTreeMap::new();
    for (entry, landed) in settled {
        let Landed::Landed { landing, .. } = landed else {
            continue;
        };
        let named = match entry.key == key {
            true => issues.clone(),
            false => {
                issues_fixed(root, &entry.commits, Instant::now() + BUDGET).unwrap_or_default()
            }
        };
        let all: Vec<_> = named.fixed.union(&named.deferred).copied().collect();
        if all.is_empty() {
            continue;
        }
        let output = match super::gate_log::for_result(log, landed).filter(|path| path.is_file()) {
            Some(path) => Ok(path),
            None => super::gate_log::archive(log, &landing.tree_oid).map(|(_, path)| path),
        };
        let (shut, open) = match output {
            Ok(_) if repo.is_none() => (Vec::new(), all),
            Ok(path) => {
                let commit = &landing.commit_oid;
                if let Some(ci) = &ci {
                    let green = proofs.entry(commit).or_insert_with(|| {
                        config.onto == "main" && issue_ci_green(root, ci, base, commit, &path)
                    });
                    if *green {
                        close_issues(root, &command, &all, commit, &path)
                    } else {
                        (Vec::new(), all)
                    }
                } else {
                    let legacy: Vec<_> = named.fixed.difference(&named.deferred).copied().collect();
                    let (shut, mut open) = close_issues(root, &command, &legacy, commit, &path);
                    open.extend(named.deferred);
                    (shut, open)
                }
            }
            Err(error) => {
                crate::text::log_line::log_text(&format!(
                    "Could not open the issue-close log for {}: {error}",
                    landing.commit_oid
                ));
                (Vec::new(), all)
            }
        };
        if entry.key == key {
            (closed, not_closed) = (shut, open);
        }
    }
    (closed, not_closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> String {
        parse(text.as_bytes()).unwrap_err().to_string()
    }

    #[test]
    fn a_full_configuration_is_read_with_its_defaults() {
        let config = parse(br#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"]}"#);
        assert_eq!(
            config.unwrap(),
            Config {
                onto: "trunk".into(),
                remote: "origin".into(),
                gate: vec!["sh".into(), "gate.sh".into()],
                timeout_s: DEFAULT_TIMEOUT_S,
                close_issue: None,
                issue_ci: None,
                promote: false,
                quarantine: None,
                ignored: Vec::new(),
                ignored_warning: None,
            }
        );
        let config = parse(
            br#"{"version": 1, "onto": "main", "remote": "up", "gate": ["make"], "timeout_s": 60, "promote": true}"#,
        )
        .unwrap();
        assert_eq!(
            (config.remote.as_str(), config.timeout_s, config.promote),
            ("up", 60, true)
        );
    }

    #[test]
    fn a_misspelt_gate_another_version_or_no_gate_is_refused() {
        assert!(
            error(r#"{"version": 1, "onto": "trunk", "gates": ["make"]}"#)
                .contains("missing field `gate`")
        );
        assert!(
            error(r#"{"version": 1, "onto": "trunk", "gate": ["make"], "gates": ["x"]}"#)
                .contains("did you mean `gate`?")
        );
        assert!(
            parse(br#"{"version": 1, "onto": "trunk", "gate": ["make"], "protected": ["x"]}"#)
                .unwrap()
                .ignored
                .contains(&r#""protected""#.to_owned())
        );
        assert!(
            error(r#"{"version": 1, "requires": "999.0.0", "onto": "trunk", "gate": ["make"]}"#)
                .contains("install LangSpan 999.0.0 or later")
        );
        assert!(
            error(r#"{"version": 2, "onto": "trunk", "gate": ["make"]}"#).contains("version 2")
        );
        assert!(error(r#"{"version": 1, "onto": "trunk", "gate": []}"#).contains("has no gate"));
        assert!(error(r#"{"version": 1, "onto": "trunk", "gate": [""]}"#).contains("has no gate"));
        assert!(error(r#"{"version": 1, "onto": "trunk"}"#).contains("missing field"));
        assert!(error("not json").contains("is not valid"));
    }

    #[test]
    fn only_a_closing_keyword_before_an_issue_number_names_an_issue_fixed() {
        let mut issues = std::collections::BTreeSet::new();
        for message in [
            "feat: x\n\nFixes #725",
            "fix: y (Closes #3, resolves: #4.)",
            "FIXED #9\nfixes #725",
            "Part of #10\nRefs #11\nfixes #12abc\nfixes 13\nfix #\nprefixes #14",
        ] {
            fixed_issues(message, &mut issues);
        }
        assert_eq!(issues.into_iter().collect::<Vec<_>>(), [3, 4, 9, 725]);
    }

    #[test]
    fn a_close_issue_command_must_be_bounded_and_name_the_issue() {
        let config = parse(
            br#"{"version": 1, "onto": "t", "gate": ["make"], "close_issue": ["gh", "issue", "close", "{issue}"]}"#,
        )
        .unwrap();
        assert_eq!(config.close_issue.unwrap()[3], "{issue}");
        let ours = parse(include_bytes!("../../../.langspan/land.json")).unwrap();
        assert_eq!(
            ours.close_issue.as_ref().unwrap()[..3],
            ["gh", "issue", "close"]
        );
        assert!(ours.issue_ci.is_some());
        for close in [r#"[]"#, r#"["gh", "issue", "close"]"#, r#"["", "{issue}"]"#] {
            let text = format!(
                r#"{{"version": 1, "onto": "t", "gate": ["make"], "close_issue": {close}}}"#
            );
            assert!(error(&text).contains("close_issue"), "{close}");
        }
    }

    #[test]
    fn names_that_git_could_read_as_options_and_unbounded_gates_are_refused() {
        for (onto, remote) in [
            ("-x", "origin"),
            ("trunk", "--upload-pack=x"),
            ("a..b", "o"),
        ] {
            let text = format!(
                r#"{{"version": 1, "onto": "{onto}", "remote": "{remote}", "gate": ["make"]}}"#
            );
            assert!(
                error(&text).contains("not a plain branch"),
                "{onto} {remote}"
            );
        }
        let long = format!(r#"["{}"]"#, "x".repeat(MAX_WORD_BYTES + 1));
        let many = serde_json::to_string(&vec!["x"; MAX_WORDS + 1]).unwrap();
        for gate in [long, many, r#"["a\u0000b"]"#.into()] {
            let text = format!(r#"{{"version": 1, "onto": "trunk", "gate": {gate}}}"#);
            assert!(error(&text).contains("more than"), "{gate}");
        }
        for timeout in [0, MAX_CHECK_TIMEOUT_S + 1] {
            let text = format!(
                r#"{{"version": 1, "onto": "t", "gate": ["make"], "timeout_s": {timeout}}}"#
            );
            assert!(error(&text).contains("timeout_s"), "{timeout}");
        }
    }

    #[test]
    fn a_quarantine_names_a_path_inside_the_repository() {
        let config = parse(
            br#"{"version": 1, "onto": "trunk", "gate": ["make"], "quarantine": ".langspan/quarantine.json"}"#,
        )
        .unwrap();
        assert_eq!(
            config.quarantine.as_deref(),
            Some(".langspan/quarantine.json")
        );
        for bad in [
            "",
            "/etc/q.json",
            "../q.json",
            "a//q.json",
            "a/./q.json",
            "q\n.json",
        ] {
            let text = format!(
                r#"{{"version": 1, "onto": "trunk", "gate": ["make"], "quarantine": {}}}"#,
                serde_json::to_string(bad).unwrap()
            );
            assert!(error(&text).contains("has quarantine"), "{bad:?}");
        }
    }
}
