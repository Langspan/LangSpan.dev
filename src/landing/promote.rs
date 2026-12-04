//! `langspan promote` (issue #727): one rolling pull request from the
//! integration branch `.langspan/land.json` names to the remote's default
//! branch, opened or brought up to date, and with `--merge` merged once
//! every check GitHub reports on its head commit has passed.
//!
//! It lists what the integration branch has that neither the default branch
//! nor the head of the last merged promotion has. A squash merge leaves the
//! branch's older commits off the default branch for ever, so counting from
//! the default branch alone would list them again on every promotion.
//!
//! Nothing is pushed. The default branch changes only when GitHub merges
//! the pull request under the branch's own rules, and only at the head
//! commit whose checks passed (`gh pr merge --match-head-commit`), so a
//! landing that arrives meanwhile is never merged unchecked. GitHub is
//! reached through the person's own `gh`, which keeps every credential.
//!
//! The default branch is merged back into the integration branch (issue
//! #877) whenever the integration branch lacks it: before a snapshot is
//! opened, and again after a promotion is merged, so the next promotion and
//! every landing start from what the default branch has (its squash
//! commits, releases and their fixtures). The merge is made in the object
//! database under the push turn, and pushed without force. A conflict goes
//! the integration branch's way, its content and its side of a change
//! against a deletion, since what the default branch has came from it; any
//! other conflict pushes nothing and is reported.
//!
//! Small batches (issue #740): nothing holds a green branch back to gather
//! more landings, so `--merge` asks for the merge the first time every check
//! has passed. Each run reports its batch, the landings it carries and the
//! oldest of them, and the pull request body keeps that record. A landing's
//! time is its commit's committer time, which `land` sets when it replays
//! the commit onto the integration branch. A batch over the repository's
//! `max_batch` warns the person.

pub(super) mod admission;
mod diagnostic;
mod merge_back_gate;
mod postsubmit;
mod reconcile;
pub(super) mod repair;
mod squash_base;

pub use squash_base::integration_branch_sync_base;

use super::gate;
use crate::{
    git,
    integrate::{self, Merge, Wins},
    value::gh,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

/// Fetches, the default branch and every `gh` call together.
const BUDGET: Duration = Duration::from_secs(120);
/// One `gh` call.
const CALL: Duration = Duration::from_secs(20);
/// Commits read for the issues they fix, and listed in the body.
const MAX_READ: usize = 5000;
const MAX_LISTED: usize = 200;
const MAX_SUBJECT: usize = 150;
const MAX_FIXES: usize = 100;
/// The most recent pull requests merged into the default branch read for
/// the heads they took.
const MERGED_READ: &str = "100";
const MERGED_FIELDS: &str = "headRefName,headRefOid,isCrossRepository,mergedAt,mergeCommit";
/// How long merging the default branch back waits for the push turn; the
/// next run tries again.
const MERGE_BACK_WAIT_S: u64 = 120;

/// What `promote` found and did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Promotion {
    /// The integration branch and the default branch it is promoted into.
    pub onto: String,
    pub into: String,
    /// The integration branch's commit the listing is of.
    pub head: String,
    /// The head of the last merged promotion, when one is known here.
    pub since: Option<String>,
    /// Commits since then, merges left out, and the issues they fix.
    pub changes: usize,
    pub fixes: Vec<u64>,
    /// The batch `changes` makes: its oldest landing and whether it is over
    /// the limit.
    pub batch: Batch,
    #[serde(flatten)]
    pub result: Promoted,
    /// The verdict recorded for `land` when the pull request is at `head`
    /// and a check on it failed or every one passed (issue #739); absent
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Line>,
    /// What merging the default branch back into the integration branch
    /// did; absent when the integration branch already had it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_back: Option<MergedBack>,
    /// Failure routing, repeat-promotion suppression, focused verification and
    /// repair timings (issue #1044); absent when no repair state applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<Repair>,
}

/// Failure routing, suppression, focused verification and repair timings for a
/// failing required promotion check (issue #1044).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Repair {
    pub candidate: String,
    pub check: String,
    pub job: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_url: Option<String>,
    pub kind: String,
    pub diagnostic: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub routed_to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    pub notice_sent: bool,
    pub suppressed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused_check: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused_log: Option<String>,
    pub detected_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notified_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_to_notice_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_corrected_candidate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrected_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_to_corrected_ms: Option<u64>,
    pub next_step: String,
}

/// Merging the default branch back into the integration branch (issue
/// #877).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum MergedBack {
    /// `commit`, the merge of the default branch at `main`, was pushed to
    /// the integration branch.
    Merged { commit: String, main: String },
    /// A conflict neither side's content settles, such as a rename against
    /// a rename; nothing was pushed.
    Conflict { main: String, paths: Vec<String> },
    /// The merge's tree differs from the integration branch's, and the
    /// gate failed or did not finish on it; nothing was pushed. Its output
    /// is in `log`.
    GateFailed {
        commit: String,
        main: String,
        log: String,
    },
    /// Not this run: the push turn stayed busy, the branch moved, or the
    /// coordinator could not be asked. The next run tries again.
    NotNow { reason: String },
}

/// A promotion's batch. Its size is the promotion's `changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Batch {
    /// The oldest landing's short ID, its landing time as Git gives it (ISO
    /// 8601 at the committer's offset) and in Unix milliseconds, and its age
    /// in seconds when `promote` ran; absent with no landing.
    pub oldest: Option<String>,
    pub oldest_landed_at: Option<String>,
    pub oldest_landed_ms: Option<u64>,
    pub oldest_age_s: Option<u64>,
    /// `.langspan/land.json`'s `max_batch`, and whether `changes` is over it.
    pub max_batch: usize,
    pub over: bool,
}

/// A landing as `landed` reads it: short ID, milliseconds and ISO time.
type Landing = (String, u64, String);

impl Batch {
    /// The batch of `landings` whose oldest is `oldest`, at `now_ms`.
    fn new(landings: usize, oldest: Option<Landing>, max_batch: usize, now_ms: u64) -> Self {
        let (oldest, oldest_landed_ms, oldest_landed_at) = match oldest {
            Some((id, ms, at)) => (Some(id), Some(ms), Some(at)),
            None => (None, None, None),
        };
        Self {
            oldest_age_s: oldest_landed_ms.map(|at| now_ms.saturating_sub(at) / 1000),
            oldest,
            oldest_landed_at,
            oldest_landed_ms,
            max_batch,
            over: landings > max_batch,
        }
    }

    /// The body's record of it. It names times, not ages, so the same batch
    /// gives the same text on every run.
    fn record(&self, landings: usize, onto: &str) -> String {
        let mut line = format!("Batch: {landings} landing(s)");
        if let (Some(oldest), Some(at)) = (&self.oldest, &self.oldest_landed_at) {
            line.push_str(&format!(", the oldest {oldest} landed {}", shown(at)));
        }
        line.push_str(".\n");
        if self.over {
            line.push_str(&format!(
                "Over this repository's max_batch of {}: promote as soon as `{onto}` is green, rather than waiting for more.\n",
                self.max_batch
            ));
        }
        line
    }
}

/// What every check on the integration branch's head says, as recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Line {
    /// A check failed: `land` holds all but the commits with `fix_line`.
    Red { fix_line: String },
    /// Every check passed: a stopped line starts again.
    Green,
    /// The coordinator could not record it, so `land` doesn't know it.
    NotRecorded { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Promoted {
    /// The default branch has every change; no pull request is opened.
    NothingToPromote,
    /// `--dry-run`: what the pull request would say.
    DryRun {
        title: String,
        body: String,
    },
    Opened {
        url: String,
    },
    /// `changed` is false when its title and body already said this.
    Updated {
        url: String,
        changed: bool,
    },
    /// GitHub was asked to merge it at `head`; its rules decide when.
    MergeRequested {
        url: String,
        checks: usize,
    },
    /// `--merge`: these required checks are still running, so GitHub was
    /// asked to merge it at `head` once they pass.
    AutoMergeRequested {
        url: String,
        checks: Vec<String>,
    },
    /// `--merge`: not merged, because these checks have not passed.
    ChecksPending {
        url: String,
        checks: Vec<String>,
    },
    ChecksFailed {
        url: String,
        checks: Vec<String>,
    },
    /// `--merge`: GitHub's head for it is not `head` yet.
    HeadNotCurrent {
        url: String,
        pull_request_head: String,
    },
    /// A known reproducible failure on `failed_head` awaits a verified repair;
    /// no repeat promotion was launched (issue #1044).
    RepairPending {
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        failed_head: String,
        check: String,
        reason: String,
    },
}

impl Promotion {
    pub fn exit_code(&self) -> u8 {
        match self.result {
            Promoted::ChecksFailed { .. } | Promoted::RepairPending { .. } => 1,
            Promoted::ChecksPending { .. } | Promoted::HeadNotCurrent { .. } => 7,
            _ => 0,
        }
    }
}

/// One entry of GitHub's status check rollup: a check run or a status.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    #[serde(default)]
    details_url: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    is_cross_repository: Option<bool>,
    number: u64,
    url: String,
    title: String,
    body: String,
    head_ref_oid: String,
    #[serde(default)]
    head_ref_name: String,
    #[serde(default)]
    mergeable: Option<String>,
    #[serde(default)]
    status_check_rollup: Vec<Check>,
}

/// The prefix of the snapshot branches `promote` opens its pull requests
/// from.
const SNAPSHOT: &str = "promote/";

/// The snapshot branch for `head`.
fn snapshot_branch(head: &str) -> String {
    format!("{SNAPSHOT}{}", head.get(..12).unwrap_or(head))
}

/// Ask GitHub to squash-merge pull request `number` at `head` only; a
/// snapshot branch is spent once merged and is deleted with it.
fn merge_pull(
    gh: &Path,
    repository: &str,
    number: &str,
    head: &str,
    snapshot: bool,
    auto: bool,
    deadline: Instant,
) -> Result<(), crate::Error> {
    let mut args = vec![
        "pr",
        "merge",
        number,
        "-R",
        repository,
        "--squash",
        "--match-head-commit",
        head,
    ];
    if snapshot {
        args.push("--delete-branch");
    }
    if auto {
        args.push("--auto");
    }
    call(gh, &args, deadline).map(drop)
}

/// A pull request's place and text.
struct Pull<'a> {
    gh: &'a Path,
    repository: &'a str,
    into: &'a str,
    title: &'a str,
    body: &'a str,
    admission: Option<&'a admission::Admission<'a>>,
    main: &'a str,
}

impl Pull<'_> {
    fn update(&self, open: &Open, number: &str, deadline: Instant) -> Result<bool, crate::Error> {
        let changed = open.title != self.title || open.body.trim_end() != self.body.trim_end();
        if changed {
            let args = [
                "pr",
                "edit",
                number,
                "-R",
                self.repository,
                "--title",
                self.title,
                "--body",
                self.body,
            ];
            call(self.gh, &args, deadline)?;
        }
        Ok(changed)
    }
}

/// Open the pull request from `branch`, first pushing `head` to it when
/// `push`: a new snapshot branch, never forced, since it names one commit.
/// Returns its URL.
fn open_pull(
    root: &Path,
    remote: &str,
    pull: &Pull,
    branch: &str,
    head: &str,
    push: bool,
    deadline: Instant,
) -> Result<String, crate::Error> {
    pull.verify(head)?;
    if push && !integrate::push(root, remote, branch, head, deadline)? {
        return Err(format!("git push of {branch} was refused; nothing was opened").into());
    }
    pull.verify(head)?;
    let args = [
        "pr",
        "create",
        "-R",
        pull.repository,
        "--head",
        branch,
        "--base",
        pull.into,
        "--title",
        pull.title,
        "--body",
        pull.body,
    ];
    let url = String::from_utf8_lossy(&call(pull.gh, &args, deadline)?)
        .trim()
        .to_owned();
    Ok(shown(&url))
}

/// The pull request just opened at `url`. With `merge`, no check has
/// reported on it yet, so GitHub is asked to merge it at `head` once the
/// default branch's required checks pass, when those rules can be read and
/// require some; otherwise a later `--merge` decides.
fn opened(
    pull: &Pull,
    url: String,
    head: &str,
    snapshot: bool,
    merge: bool,
    deadline: Instant,
) -> Result<Promoted, crate::Error> {
    let required = (merge && pull.admission.is_none())
        .then(|| required_checks(pull.gh, pull.repository, pull.into, deadline))
        .flatten()
        .filter(|names| !names.is_empty());
    let Some(names) = required else {
        return Ok(Promoted::Opened { url });
    };
    merge_pull(
        pull.gh,
        pull.repository,
        &url,
        head,
        snapshot,
        true,
        deadline,
    )?;
    Ok(Promoted::AutoMergeRequested {
        url,
        checks: names.into_iter().collect(),
    })
}

/// The open pull request into `into` from a snapshot branch, if there is
/// one; the newest when there are several.
fn open_snapshot(
    gh: &Path,
    repository: &str,
    into: &str,
    deadline: Instant,
) -> Result<Option<Open>, crate::Error> {
    let fields = "number,url,title,body,headRefOid,headRefName,isCrossRepository,mergeable,statusCheckRollup";
    let args = [
        "pr", "list", "-R", repository, "--base", into, "--state", "open", "--json", fields, "-L",
        "50",
    ];
    let open: Vec<Open> = serde_json::from_slice(&call(gh, &args, deadline)?).map_err(|e| {
        format!("gh pr list gave an answer that is not a list of pull requests: {e}")
    })?;
    Ok(open
        .into_iter()
        .filter(|open| open.head_ref_name.starts_with(SNAPSHOT))
        .max_by_key(|open| open.number))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Merged {
    head_ref_name: String,
    is_cross_repository: bool,
    head_ref_oid: String,
    merged_at: Option<String>,
    #[serde(default)]
    merge_commit: Option<MergeCommit>,
}

#[derive(Debug, Clone, Deserialize)]
struct MergeCommit {
    oid: String,
}

impl Merged {
    /// A snapshot may advance after creation. Its branch keeps the original
    /// short ID even when GitHub records a different final head.
    fn promotion_branch(&self, onto: &str) -> bool {
        !self.is_cross_repository
            && (self.head_ref_name == onto
                || [(SNAPSHOT, 12), ("milestone/", 8)]
                    .iter()
                    .any(|(prefix, len)| {
                        self.head_ref_name.strip_prefix(prefix).is_some_and(|id| {
                            id.len() == *len && id.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                    }))
    }
}

/// The names of the status checks a branch's rules require, from GitHub's
/// rules for `branch`; `None` when the rules can't be read or require none.
fn required_checks(
    gh: &Path,
    repository: &str,
    branch: &str,
    deadline: Instant,
) -> Option<BTreeSet<String>> {
    read_required_checks(gh, repository, branch, deadline, false)
}

/// Reconciliation has no subsequent GitHub merge request to enforce an
/// ambiguous rule. Only rules the local check can fully verify count.
fn required_checks_for_reconciliation(
    gh: &Path,
    repository: &str,
    branch: &str,
    deadline: Instant,
) -> Option<BTreeSet<String>> {
    read_required_checks(gh, repository, branch, deadline, true)
}

fn read_required_checks(
    gh: &Path,
    repository: &str,
    branch: &str,
    deadline: Instant,
    exact: bool,
) -> Option<BTreeSet<String>> {
    let path = format!("repos/{repository}/rules/branches/{branch}");
    let answer = call(gh, &["api", &path], deadline).ok()?;
    let rules: Vec<serde_json::Value> = serde_json::from_slice(&answer).ok()?;
    if exact {
        for rule in &rules {
            if rule.get("type")?.as_str()? == "required_status_checks" {
                for check in rule
                    .pointer("/parameters/required_status_checks")?
                    .as_array()?
                {
                    let context = check.get("context")?.as_str()?;
                    if context.is_empty()
                        || shown(context) != context
                        || check
                            .get("integration_id")
                            .is_some_and(|id| !id.is_null() && id.as_i64() != Some(-1))
                    {
                        return None;
                    }
                }
            }
        }
    }
    let names: BTreeSet<String> = rules
        .iter()
        .filter(|rule| rule.get("type").and_then(|t| t.as_str()) == Some("required_status_checks"))
        .filter_map(|rule| {
            rule.pointer("/parameters/required_status_checks")?
                .as_array()
                .cloned()
        })
        .flatten()
        .filter_map(|check| Some(shown(check.get("context")?.as_str()?)))
        .collect();
    (!names.is_empty()).then_some(names)
}

/// The verdict on `checks`, from only the checks `into`'s rules require
/// (30 November 2026: a CLA check GitHub doesn't require failed on the
/// authors of old commits and would have held every promotion); every check
/// when the rules can't be read, as before. Returns the required check set
/// when GitHub's rules were read.
fn verdict(
    gh: &Path,
    repository: &str,
    into: &str,
    checks: &[Check],
    deadline: Instant,
) -> (Vec<String>, bool, Option<BTreeSet<String>>) {
    let required = required_checks(gh, repository, into, deadline);
    let (names, failed) = not_passed(&deciding(checks, required.as_ref()));
    (names, failed, required)
}

/// The checks that decide: with `required`, those it names, and a stand-in
/// still running for each it names that hasn't reported; else every check.
fn deciding(checks: &[Check], required: Option<&BTreeSet<String>>) -> Vec<Check> {
    let Some(required) = required else {
        return checks.to_vec();
    };
    let name = |check: &Check| {
        check
            .name
            .clone()
            .or(check.context.clone())
            .unwrap_or_default()
    };
    let mut deciding: Vec<Check> = checks
        .iter()
        .filter(|check| required.contains(&shown(&name(check))))
        .cloned()
        .collect();
    let missing: Vec<String> = required
        .iter()
        .filter(|r| !deciding.iter().any(|c| &shown(&name(c)) == *r))
        .cloned()
        .collect();
    for missing in missing {
        deciding.push(Check {
            name: Some(missing),
            context: None,
            status: Some("QUEUED".into()),
            conclusion: None,
            state: None,
            details_url: None,
            target_url: None,
            completed_at: None,
        });
    }
    deciding
}

/// Every check's verdict: the names not passed, and whether one failed.
/// A check passes only when it completed with success, skipped or neutral.
/// No check at all is not a pass.
fn not_passed(checks: &[Check]) -> (Vec<String>, bool) {
    let mut waiting = Vec::new();
    let mut failed = false;
    for check in checks {
        let name = check.name.clone().or(check.context.clone());
        let verdict = match (&check.state, &check.status, &check.conclusion) {
            (Some(state), _, _) => match state.as_str() {
                "SUCCESS" => None,
                "PENDING" | "EXPECTED" => Some(false),
                _ => Some(true),
            },
            (None, Some(status), _) if status != "COMPLETED" => Some(false),
            (None, _, Some(c)) if ["SUCCESS", "SKIPPED", "NEUTRAL"].contains(&c.as_str()) => None,
            _ => Some(true),
        };
        if let Some(failure) = verdict {
            failed |= failure;
            waiting.push(shown(&name.unwrap_or_else(|| "unnamed check".into())));
        }
    }
    if checks.is_empty() {
        waiting.push("no check has reported on it yet".into());
    }
    (waiting, failed)
}

/// Repository text made fit for one line: control characters replaced and
/// at most `MAX_SUBJECT` characters.
fn shown(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SUBJECT)
        .collect();
    line.trim().to_owned()
}

/// The title and body for `changes` commits (`(short ID, message)`), of
/// `total`. Commit subjects are repository text: they are indented as a
/// code block, so none renders as markdown or mentions anyone.
#[allow(clippy::too_many_arguments)]
fn text(
    onto: &str,
    into: &str,
    since: Option<&str>,
    changes: &[(String, String)],
    total: usize,
    fixes: &[u64],
    batch: &Batch,
    commit_override: bool,
    lost: bool,
) -> (String, String) {
    let title = format!("{}: land {total} change(s) from {onto}", kind(changes));
    let from = match since {
        Some(head) => format!(
            "the last promotion merged {}",
            head.get(..12).unwrap_or(head)
        ),
        None => format!("`{into}`"),
    };
    let mut body = format!(
        "What landed on `{onto}` since {from}, to merge into `{into}` ({total} commit(s)):\n\n"
    );
    for (commit, message) in changes.iter().take(MAX_LISTED) {
        body.push_str(&format!(
            "    {commit} {}\n",
            shown(message.lines().next().unwrap_or_default())
        ));
    }
    if total > MAX_LISTED {
        body.push_str(&format!("    and {} more\n", total - MAX_LISTED));
    }
    body.push('\n');
    body.push_str(&batch.record(total, onto));
    if !fixes.is_empty() {
        body.push('\n');
    }
    for issue in fixes {
        body.push_str(&format!("Fixes #{issue}\n"));
    }
    if lost {
        body.push_str("\nA previous promotion's head could not be placed in this history, so the list above may repeat changes already promoted. What merges is this branch's tree either way; only the list and its release notes may repeat.\n");
    }
    body.push_str("\nKept current by `langspan promote`; `promote --merge` merges it only once every check on its head commit has passed.\n");
    if commit_override {
        body.push_str(&override_block(changes));
    }
    (title, body)
}

/// A Conventional Commits type for the squash commit: `feat` when a change
/// is a feature, else `fix` when one is a fix, else `chore`. Release tools
/// such as release-please read only conventional messages, so a promotion
/// titled otherwise would release nothing (issue #877).
fn kind(changes: &[(String, String)]) -> &'static str {
    let types: Vec<&str> = changes
        .iter()
        .filter_map(|(_, message)| conventional(message.lines().next().unwrap_or_default()))
        .collect();
    if types.contains(&"feat") {
        "feat"
    } else if types.contains(&"fix") {
        "fix"
    } else {
        "chore"
    }
}

/// The type of a conventional subject (`type(scope)!: text`), if it is one.
fn conventional(subject: &str) -> Option<&str> {
    let (head, text) = subject.split_once(": ")?;
    let head = head.strip_suffix('!').unwrap_or(head);
    let kind = head.split_once('(').map_or(
        head,
        |(kind, scope)| {
            if scope.ends_with(')') { kind } else { "" }
        },
    );
    let valid =
        !kind.is_empty() && kind.chars().all(|c| c.is_ascii_lowercase()) && !text.trim().is_empty();
    valid.then_some(kind)
}

/// release-please's commit override: each landed conventional subject on a
/// line of its own, so the squash commit releases every change, not only
/// its title. Subjects are repository text made fit for one line; a line
/// that isn't conventional is left out, as release-please would skip it.
fn override_block(changes: &[(String, String)]) -> String {
    let mut block = String::from("\nBEGIN_COMMIT_OVERRIDE\n");
    for (_, message) in changes.iter().take(MAX_LISTED) {
        let subject = shown(message.lines().next().unwrap_or_default());
        // A line with an `@` is left out: GitHub would read it as a mention.
        if conventional(&subject).is_some() && !subject.contains('@') {
            block.push_str(&subject);
            block.push('\n');
        }
    }
    block.push_str("END_COMMIT_OVERRIDE\n");
    block
}

/// `gh` with `args`, its standard output, or what failed and what to do.
fn call(gh: &Path, args: &[&str], deadline: Instant) -> Result<Vec<u8>, crate::Error> {
    let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    match gh::run(gh, args, deadline.min(Instant::now() + CALL), true)? {
        (Some(0), out) => Ok(out),
        (code, _) => Err(format!(
            "gh {what} failed (exit {}); check that `gh auth status` passes and that this sign-in can write pull requests to the repository",
            code.map_or("none".into(), |c| c.to_string())
        )
        .into()),
    }
}

/// The heads of the merged pull requests that are in `head`'s history,
/// newest merge first: whatever branch carried one (the integration branch,
/// or a snapshot of it), its commits reached the default branch, even when
/// a squash merge left them off its history.
///
/// A rewritten history keeps a promoted commit's tree under a new ID, so a
/// recorded head that is no longer an ancestor is placed by its tree. A head
/// that had the default branch merged in before a squash merge has neither;
/// it is placed as it is when its merge commit is in `head`'s history, which
/// then has everything it carried. The
/// second return is true when a merged same-repository integration or
/// snapshot branch cannot be placed. Unrelated PR objects are often present
/// after fetching review branches and do not establish a missing promotion.
fn promoted(
    root: &Path,
    head: &str,
    onto: &str,
    mut merged: Vec<Merged>,
    deadline: Instant,
) -> (Vec<String>, bool) {
    let oid = |text: &str| text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit());
    merged.sort_by(|a, b| b.merged_at.cmp(&a.merged_at));
    let ancestor = |commit: &str| {
        let args = ["merge-base", "--is-ancestor", commit, head];
        git::run_with_env(root, &args, &[], deadline, 64).is_ok_and(|(status, _)| status.success())
    };
    let tree = |commit: &str| {
        let spec = format!("{commit}^{{tree}}");
        let args = ["rev-parse", "--verify", &spec];
        git::output(root, &args, deadline, 64)
            .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
            .ok()
            .filter(|tree| oid(tree))
    };
    // `head`'s history by tree, newest commit first; read only if a
    // recorded head needs placing by tree.
    let mut by_tree: Option<BTreeMap<String, String>> = None;
    let mut placed = Vec::new();
    let mut lost = false;
    for pr in merged {
        let expected = pr.promotion_branch(onto);
        let commit = pr.head_ref_oid;
        if !oid(&commit) {
            lost |= expected;
            continue;
        }
        if ancestor(&commit) {
            placed.push(commit);
            continue;
        }
        let Some(tree) = tree(&commit) else {
            lost |= expected;
            continue;
        };
        let by_tree = by_tree.get_or_insert_with(|| {
            let args = ["log", "--format=%H %T", head];
            let mut map = BTreeMap::new();
            if let Ok(out) = git::output(root, &args, deadline, 16 << 20) {
                for line in String::from_utf8_lossy(&out).lines() {
                    if let Some((commit, tree)) = line.split_once(' ') {
                        map.entry(tree.to_owned())
                            .or_insert_with(|| commit.to_owned());
                    }
                }
            }
            map
        });
        match by_tree.get(&tree) {
            Some(found) => placed.push(found.clone()),
            None if pr
                .merge_commit
                .as_ref()
                .is_some_and(|merge| oid(&merge.oid) && ancestor(&merge.oid)) =>
            {
                placed.push(commit);
            }
            None => lost |= expected,
        }
    }
    (placed, lost)
}

/// What `landed` reads.
type Listing = (usize, Vec<(String, String)>, Vec<u64>, Option<Landing>);

/// What `head` has that `main` and the `promoted` heads lack, merges left
/// out: how many commits, the newest `MAX_READ` as (short ID, message), the
/// issues those messages fix, and the oldest of all of them by committer
/// time.
fn landed(
    root: &Path,
    head: &str,
    main: &str,
    promoted: &[String],
    deadline: Instant,
) -> Result<Listing, crate::Error> {
    let mut range = vec![head.to_owned(), format!("^{main}")];
    range.extend(promoted.iter().map(|oid| format!("^{oid}")));
    let range: Vec<&str> = range.iter().map(String::as_str).collect();
    let count = ["rev-list", "--count", "--no-merges"];
    let count = [count.as_slice(), &range, &["--"]].concat();
    let total = String::from_utf8_lossy(&git::output(root, &count, deadline, 64)?)
        .trim()
        .parse()
        .map_err(|e| format!("git rev-list --count gave no count: {e}"))?;
    let limit = format!("-n{MAX_READ}");
    let format = ["log", "--no-merges", "-z", "--format=%h%x1f%B", &limit];
    let log = git::output(
        root,
        &[format.as_slice(), &range, &["--"]].concat(),
        deadline,
        16 << 20,
    )?;
    let changes: Vec<(String, String)> = String::from_utf8_lossy(&log)
        .split('\0')
        .filter_map(|entry| entry.trim_start_matches('\n').split_once('\x1f'))
        .map(|(commit, message)| (commit.to_owned(), message.to_owned()))
        .collect();
    let mut fixes = BTreeSet::new();
    for (_, message) in &changes {
        gate::fixed_issues(message, &mut fixes);
    }
    // Every commit's time, not only the newest `MAX_READ`'s: Git lists them
    // newest first by default, but a commit's time is not its order.
    let times = ["log", "--no-merges", "--format=%ct %h %cI"];
    let times = git::output(
        root,
        &[times.as_slice(), &range, &["--"]].concat(),
        deadline,
        16 << 20,
    )?;
    let oldest = String::from_utf8_lossy(&times)
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            let ms = words.next()?.parse::<u64>().ok()?.saturating_mul(1000);
            Some((ms, words.next()?.to_owned(), words.next()?.to_owned()))
        })
        .min()
        .map(|(ms, id, at)| (id, ms, at));
    let fixes = fixes.into_iter().take(MAX_FIXES).collect();
    Ok((total, changes, fixes, oldest))
}

/// Merge the default branch `into` back into the integration branch `onto`
/// when `onto` lacks it, under the push turn. `None` when it has it.
fn merge_back(
    state_dir: &Path,
    root: &Path,
    remote: &str,
    onto: &str,
    into: &str,
    github: (&Path, &str),
    admission: Option<&admission::Admission<'_>>,
) -> Option<MergedBack> {
    let not_now = |reason: String| Some(MergedBack::NotNow { reason });
    let deadline = Instant::now() + BUDGET;
    let lacks = || -> Result<Option<(String, String)>, crate::Error> {
        let tip = integrate::remote_tip(root, remote, onto, deadline)?;
        let main = integrate::remote_tip(root, remote, into, deadline)?;
        Ok((!integrate::is_ancestor(root, &main, &tip, deadline)?).then_some((tip, main)))
    };
    let tip = match lacks() {
        Ok(None) => return None,
        Ok(Some((tip, _))) => tip,
        Err(e) => return not_now(format!("could not compare {onto} with {into}: {e}")),
    };
    // A red line may already have been promoted. Check it before waiting
    // for the push turn so promote can inspect the original integration tip.
    let stopped = |tip: &str, deadline| -> Result<Option<String>, crate::Error> {
        let (state, _) = crate::client::status_from(state_dir, &["checks"])?;
        super::line::red(&state, root, tip, deadline)
    };
    match stopped(&tip, deadline) {
        Ok(Some(red)) => return not_now(format!("the promotion line is stopped at {red}")),
        Err(error) => return not_now(format!("could not check the promotion line: {error}")),
        Ok(None) => {}
    }
    let gate = match gate::read(root, &tip, deadline) {
        Ok(config) => super::Check {
            argv: config.gate,
            timeout_s: config.timeout_s,
            symbols: false,
            log: None,
            baseline: false,
        },
        Err(e) => return not_now(format!("could not read the gate on {onto}: {e}")),
    };
    let target = match crate::client::status_from(state_dir, &["workspaces"])
        .map_err(crate::Error::from)
        .and_then(|(state, _)| gate::registered(&state, root, deadline))
    {
        Ok((_, workspace_id)) => super::Target {
            workspace_id,
            remote: remote.to_owned(),
            onto: onto.to_owned(),
            name: "promote".into(),
            branches: Vec::new(),
            shape: integrate::Shape::default(),
        },
        Err(e) => return not_now(format!("the push turn needs the coordinator: {e}")),
    };
    let log = state_dir.join(format!("land-gate-{}.log", target.workspace_id));
    let request_id = super::fresh_id("promote", "merge-back", &[into]);
    let turn = super::with_turn(
        state_dir,
        &request_id,
        &target,
        Some(&gate),
        None,
        MERGE_BACK_WAIT_S,
        1,
        None,
        |root, _, _, _| {
            let deadline = Instant::now() + BUDGET;
            // Fetched again under the turn: whatever landed meanwhile.
            let tip = integrate::remote_tip(root, remote, onto, deadline)?;
            let main = integrate::remote_tip(root, remote, into, deadline)?;
            if integrate::is_ancestor(root, &main, &tip, deadline)? {
                return Ok(None);
            }
            if let Some(red) = stopped(&tip, deadline)? {
                return Ok(not_now(format!("the promotion line is stopped at {red}")));
            }
            let base =
                squash_base::from_github(root, github, (into, onto), (&tip, &main), deadline);
            let merged =
                integrate::side_wins(root, &tip, &main, base.as_deref(), Wins::Ours, deadline)?;
            let tree = match merged {
                Merge::Clean(tree) => tree,
                Merge::Conflict { paths, .. } => {
                    return Ok(Some(MergedBack::Conflict { main, paths }));
                }
            };
            let message = format!("Merge {into} into {onto}");
            let args = [
                "commit-tree",
                &tree,
                "-p",
                &tip,
                "-p",
                &main,
                "-m",
                &message,
            ];
            let made = git::output(root, &args, deadline, 128).map_err(|e| {
                format!("{e}; a merge commit needs your Git user.name and user.email")
            })?;
            let commit = String::from_utf8_lossy(&made).trim().to_owned();
            // A tree the integration branch already has passed its gate
            // when it landed; any other, such as a release's version bump
            // meeting new code, is gated here before it is pushed.
            let tip_tree = git::output(
                root,
                &["rev-parse", &format!("{tip}^{{tree}}")],
                deadline,
                128,
            )?;
            let inputs = vec![tip.clone(), main.clone()];
            if String::from_utf8_lossy(&tip_tree).trim() != tree
                && !merge_back_gate::gate_passes(
                    state_dir,
                    root,
                    &target.workspace_id,
                    (&commit, &tree, inputs),
                    &gate,
                    &log,
                )?
            {
                let log = log.display().to_string();
                return Ok(Some(MergedBack::GateFailed { commit, main, log }));
            }
            let deadline = Instant::now() + BUDGET;
            if let Some(a) = admission {
                a.guard(Some(&tip), Some(&main), false)?;
            }
            if !integrate::push(root, remote, onto, &commit, deadline)? {
                return Ok(Some(MergedBack::NotNow {
                    reason: format!(
                        "{remote} refused the push of {commit} to {onto}, which moved; nothing was pushed"
                    ),
                }));
            }
            Ok(Some(MergedBack::Merged { commit, main }))
        },
    );
    match turn {
        Ok(Ok((Ok(done), _))) => done,
        Ok(Ok((Err(e), _))) | Err(e) => not_now(format!("merging {into} into {onto} failed: {e}")),
        Ok(Err(_busy)) => not_now(format!(
            "the push turn for {onto} stayed busy for {MERGE_BACK_WAIT_S} s"
        )),
    }
}

/// Record for `land` that a check on `head` `failed`, or every one passed.
fn record_line(state_dir: &Path, root: &Path, head: &str, failed: bool, deadline: Instant) -> Line {
    match super::line::record(state_dir, root, head, !failed, deadline) {
        Ok(()) if failed => Line::Red {
            fix_line: super::line::fix_line(head),
        },
        Ok(()) => {
            // The line starts again: landings that waited for it run now.
            super::deferred::drain(state_dir, root);
            Line::Green
        }
        Err(e) => Line::NotRecorded {
            error: e.to_string(),
        },
    }
}

/// Resolve the default branch, GitHub repository, and CLI for this remote.
fn destination(
    root: &Path,
    remote: &str,
    onto: &str,
    deadline: Instant,
) -> Result<(String, String, std::path::PathBuf), crate::Error> {
    let into = integrate::ship::default_branch(root, remote, deadline)?;
    if into == onto {
        return Err(format!(".langspan/land.json names {onto:?}, the default branch of {remote}, as the integration branch: there is nothing to promote").into());
    }
    let url_key = format!("remote.{remote}.url");
    let url = git::output(root, &["config", "--get", &url_key], deadline, 4096).unwrap_or_default();
    let repository = gh::repository(String::from_utf8_lossy(&url).trim()).ok_or_else(|| {
        format!("{remote} is not a github.com remote; promote opens its pull request on GitHub through gh")
    })?;
    let gh = gh::find(std::env::var_os("PATH").as_deref())
        .ok_or("promote needs the GitHub CLI, gh, on PATH and signed in (`gh auth login`); nothing was opened or merged")?;
    Ok((into, repository, gh))
}

/// List pull requests targeting `into` in `state` (all merged, or open from
/// `branch` when given).
fn list_pulls<T: serde::de::DeserializeOwned>(
    gh: &Path,
    repository: &str,
    into: &str,
    state: &str,
    branch: Option<&str>,
    fields: &str,
    deadline: Instant,
) -> Result<Vec<T>, crate::Error> {
    let mut args = vec!["pr", "list", "-R", repository, "--base", into];
    args.extend(["--state", state, "--json", fields]);
    match branch {
        Some(branch) => args.extend(["--head", branch, "-L", "1"]),
        None => args.extend(["-L", MERGED_READ]),
    }
    serde_json::from_slice(&call(gh, &args, deadline)?).map_err(|e| {
        format!("gh pr list gave an answer that is not a list of pull requests: {e}").into()
    })
}

/// Open, update and with `merge` merge the promotion pull request of the
/// checkout at `root`; with `dry_run`, only say what it would contain. When
/// a check on its head failed, or every one passed, that verdict is recorded
/// with the coordinator at `state_dir` for `land`.
pub fn promote(
    state_dir: &Path,
    root: &Path,
    merge: bool,
    dry_run: bool,
) -> Result<Promotion, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    let config = gate::read(root, "HEAD", deadline)?;
    let (remote, onto) = (config.remote.as_str(), config.onto.as_str());
    let (into, repository, gh) = destination(root, remote, onto, deadline)?;
    let (guard, merged_back) =
        admission::prepare(state_dir, root, &config, (&gh, &repository, &into), dry_run)?;
    let admission = guard.as_ref();
    let deadline = Instant::now() + BUDGET;
    let tip = integrate::remote_tip(root, remote, onto, deadline)?;
    let main = integrate::remote_tip(root, remote, &into, deadline)?;
    if let Some(a) = admission {
        a.guard(Some(&tip), Some(&main), false)?;
    }
    let merged: Vec<Merged> = list_pulls(
        &gh,
        &repository,
        &into,
        "merged",
        None,
        MERGED_FIELDS,
        deadline,
    )?;
    let (head, branch, pushed, initial_repair) = match repair::resolve_candidate(
        state_dir,
        root,
        &gh,
        &repository,
        &into,
        &tip,
        &main,
        &merged,
        &config,
        admission,
        dry_run,
        deadline,
    )? {
        repair::Candidate::Promote {
            head,
            branch,
            pushed,
            repair,
        } => (head, branch, pushed, repair),
        suppressed => {
            return repair::suppressed_promotion(
                root,
                &config,
                into.clone(),
                &main,
                merged,
                merged_back,
                suppressed,
                deadline,
            );
        }
    };
    let (promoted, lost) = promoted(root, &head, onto, merged, deadline);
    let since = promoted.first().cloned();
    let (total, changes, fixes, oldest) = landed(root, &head, &main, &promoted, deadline)?;
    let batch = Batch::new(total, oldest, config.max_batch, crate::shell::now_ms());
    let promotion = Promotion {
        onto: onto.to_owned(),
        into: into.clone(),
        head: head.clone(),
        since: since.clone(),
        changes: total,
        fixes: fixes.clone(),
        batch: batch.clone(),
        result: Promoted::NothingToPromote,
        line: None,
        merged_back,
        repair: initial_repair,
    };
    let done = |result| Promotion {
        result,
        ..promotion.clone()
    };
    if total == 0 {
        return reconcile_empty(
            state_dir,
            root,
            remote,
            &gh,
            &repository,
            onto,
            &head,
            &tip,
            dry_run,
            promotion,
            deadline,
        );
    }
    if let Some(a) = admission {
        a.guard(Some(&head), Some(&main), true)?;
    }
    let deadline = Instant::now() + BUDGET;
    let (title, body) = text(
        onto,
        &into,
        since.as_deref(),
        &changes,
        total,
        &fixes,
        &batch,
        config.commit_override,
        lost,
    );
    if dry_run {
        return Ok(done(Promoted::DryRun { title, body }));
    }
    let pull = Pull {
        gh: &gh,
        repository: &repository,
        into: &into,
        title: &title,
        body: &body,
        admission,
        main: &main,
    };
    let repair_ctx = repair::Context {
        state_dir,
        root,
        gh: &gh,
        repository: &repository,
        onto,
        main: &main,
        promoted: &promoted,
        config: &config,
        deadline,
    };
    open_or_update(
        &pull,
        &repair_ctx,
        remote,
        &branch,
        pushed,
        promotion,
        merge,
    )
}

#[allow(clippy::too_many_arguments)]
fn open_or_update(
    pull: &Pull<'_>,
    repair_ctx: &repair::Context<'_>,
    remote: &str,
    branch: &str,
    pushed: bool,
    promotion: Promotion,
    merge: bool,
) -> Result<Promotion, crate::Error> {
    let deadline = repair_ctx.deadline;
    let open: Vec<Open> = match pushed {
        true => Vec::new(),
        false => list_pulls(
            pull.gh,
            pull.repository,
            pull.into,
            "open",
            Some(branch),
            "number,url,title,body,headRefOid,statusCheckRollup",
            deadline,
        )?,
    };
    let Some(open) = open.into_iter().next() else {
        let head = promotion.head.clone();
        let url = open_pull(
            repair_ctx.root,
            remote,
            pull,
            branch,
            &head,
            pushed,
            deadline,
        )?;
        let result = opened(
            pull,
            url,
            &head,
            repair_ctx.config.snapshot,
            merge,
            deadline,
        )?;
        return Ok(Promotion {
            result,
            ..promotion
        });
    };
    update_open(
        repair_ctx.state_dir,
        repair_ctx.root,
        remote,
        pull,
        &open,
        promotion,
        repair_ctx,
        merge,
        repair_ctx.config.snapshot,
        deadline,
    )
}

#[allow(clippy::too_many_arguments)]
fn reconcile_empty(
    state_dir: &Path,
    root: &Path,
    remote: &str,
    gh: &Path,
    repository: &str,
    onto: &str,
    head: &str,
    tip: &str,
    dry_run: bool,
    mut outcome: Promotion,
    deadline: Instant,
) -> Result<Promotion, crate::Error> {
    if !dry_run && head == tip {
        outcome.line =
            reconcile::merged_verdict(state_dir, root, remote, gh, repository, &outcome, deadline)
                .unwrap_or_else(|e| {
                    Some(Line::NotRecorded {
                        error: e.to_string(),
                    })
                });
        if matches!(outcome.line, Some(Line::Green)) {
            outcome.repair = repair::record_green(state_dir, repository, onto, head)?;
        }
    }
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn update_open(
    state_dir: &Path,
    root: &Path,
    remote: &str,
    pull: &Pull<'_>,
    open: &Open,
    promotion: Promotion,
    repair_ctx: &repair::Context<'_>,
    merge: bool,
    snapshot: bool,
    deadline: Instant,
) -> Result<Promotion, crate::Error> {
    let (gh, repository, into) = (pull.gh, pull.repository, pull.into);
    let head = promotion.head.as_str();
    let url = shown(&open.url);
    let number = open.number.to_string();
    if pull.admission.is_some() && open.head_ref_oid != head {
        return Ok(Promotion {
            result: Promoted::HeadNotCurrent {
                url,
                pull_request_head: shown(&open.head_ref_oid),
            },
            ..promotion
        });
    }
    pull.verify(head)?;
    let changed = pull.update(open, &number, deadline)?;
    let (names, failed, required) =
        verdict(gh, repository, into, &open.status_check_rollup, deadline);
    let required_read = required.is_some();
    let green = if pull.admission.is_some() {
        required
            .as_ref()
            .is_some_and(|r| admission::required_passed(r, &open.status_check_rollup))
    } else {
        names.is_empty()
    };
    let decided = open.head_ref_oid == head && (failed || green);
    let line = decided.then(|| record_line(state_dir, root, head, failed, deadline));
    let repair = if decided && failed {
        repair::record_failure(repair_ctx, open, required.as_ref())?
    } else if decided && !failed {
        repair::record_green(state_dir, repository, &promotion.onto, head)?
    } else if promotion.repair.is_some() {
        promotion.repair.clone()
    } else {
        repair::active_for_head(state_dir, repository, &promotion.onto, head)?
    };
    let done = |result| Promotion {
        line: line.clone(),
        repair: repair.clone(),
        result,
        ..promotion.clone()
    };
    if !merge {
        return Ok(done(Promoted::Updated { url, changed }));
    }
    if open.head_ref_oid != head {
        let pull_request_head = shown(&open.head_ref_oid);
        return Ok(done(Promoted::HeadNotCurrent {
            url,
            pull_request_head,
        }));
    }
    let checks = open.status_check_rollup.len();
    if failed {
        return Ok(done(Promoted::ChecksFailed { url, checks: names }));
    }
    if let Some(a) = pull.admission {
        return Err(a.await_server(green).into());
    }
    let auto = !names.is_empty();
    if auto && !required_read {
        return Ok(done(Promoted::ChecksPending { url, checks: names }));
    }
    merge_pull(gh, repository, &number, head, snapshot, auto, deadline)?;
    if auto {
        return Ok(done(Promoted::AutoMergeRequested { url, checks: names }));
    }
    // The promotion's squash commit, back on the integration branch.
    let merged_back = merge_back(
        state_dir,
        root,
        remote,
        &promotion.onto,
        into,
        (gh, repository),
        pull.admission,
    )
    .or_else(|| promotion.merged_back.clone());
    Ok(Promotion {
        merged_back,
        ..done(Promoted::MergeRequested { url, checks })
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A promotion of nothing in particular that ended with `result`.
    pub(crate) fn promotion(result: Promoted) -> Promotion {
        Promotion {
            onto: "trunk".into(),
            into: "main".into(),
            head: "0".repeat(40),
            since: None,
            changes: 0,
            fixes: Vec::new(),
            batch: Batch::new(0, None, 20, 0),
            result,
            line: None,
            merged_back: None,
            repair: None,
        }
    }

    fn checks(json: &str) -> Vec<Check> {
        serde_json::from_str(json).unwrap()
    }

    /// `promoted` decides where the last promotion is, with no pull request
    /// opened or merged: a recorded head still in the history is kept, one
    /// rewritten away is placed by its tree, one whose tree no commit
    /// carries is reported as lost, as is a missing promotion head.
    #[test]
    fn the_previous_promotion_is_placed_without_opening_a_pull_request() {
        let root = std::env::temp_dir().join(format!("ls-promoted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        let head = || {
            git::output(&root, &["rev-parse", "HEAD"], Instant::now() + BUDGET, 64)
                .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
                .unwrap()
        };
        git(&["init", "-q", "--initial-branch=main"]);
        std::fs::write(root.join("a.txt"), "a").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "a"]);
        let kept = head();
        std::fs::write(root.join("b.txt"), "b").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "b"]);
        let rewritten = head();
        git(&[
            "commit",
            "-q",
            "--amend",
            "--no-edit",
            "--author=Re Writer <rewrite@example.invalid>",
        ]);
        let tip = head();
        let merged = |oid: &str, at: &str| Merged {
            head_ref_name: "trunk".into(),
            is_cross_repository: false,
            head_ref_oid: oid.to_owned(),
            merged_at: Some(at.to_owned()),
            merge_commit: None,
        };
        let deadline = Instant::now() + BUDGET;
        let (placed, lost) = promoted(
            &root,
            &tip,
            "trunk",
            vec![
                merged(&kept, "2026-11-27T10:00:00Z"),
                merged(&rewritten, "2026-11-28T10:00:00Z"),
            ],
            deadline,
        );
        assert_eq!(placed, vec![tip.clone(), kept], "newest merge first");
        assert!(!lost);
        std::fs::write(root.join("c.txt"), "c").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "c"]);
        let stray = head();
        // Drop the commit from the history but keep its object, so its tree
        // is known here and carried by no commit `tip` reaches.
        git(&["reset", "-q", "--soft", &tip]);
        let (placed, lost) = promoted(
            &root,
            &tip,
            "trunk",
            vec![merged(&stray, "2026-11-29T10:00:00Z")],
            deadline,
        );
        assert!(
            placed.is_empty() && lost,
            "its tree is on no commit in the history"
        );
        for name in ["milestone/0123abcd", "promote/012345abcdef"] {
            let mut pr = merged(&stray, "2026-11-29T10:00:00Z");
            pr.head_ref_name = name.into();
            assert!(
                promoted(&root, &tip, "trunk", vec![pr], deadline).1,
                "an advanced or rewritten snapshot stays under review"
            );
        }
        let unknown = "f".repeat(40);
        let (placed, lost) = promoted(
            &root,
            &tip,
            "trunk",
            vec![merged(&unknown, "2026-11-29T10:00:00Z")],
            deadline,
        );
        assert!(
            placed.is_empty() && lost,
            "a missing integration branch head requires review"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A promotion branch that had the default branch merged into it, then
    /// was squash-merged after the default branch moved on, has a head that
    /// is neither in the integration history nor carried there by tree. Its
    /// squash commit is, once the integration branch syncs with the default
    /// branch, so everything it carried is placed. Before that sync, it is not.
    #[test]
    fn a_squashed_promotion_with_main_merged_in_is_placed_by_its_merge_commit() {
        let root = std::env::temp_dir().join(format!("ls-squashed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        let head = || {
            git::output(&root, &["rev-parse", "HEAD"], Instant::now() + BUDGET, 64)
                .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
                .unwrap()
        };
        let commit = |name: &str| {
            std::fs::write(root.join(name), name).unwrap();
            git(&["add", "."]);
            git(&["commit", "-q", "-m", name]);
        };
        git(&["init", "-q", "--initial-branch=main"]);
        commit("a");
        git(&["checkout", "-q", "-b", "trunk"]);
        commit("t1");
        git(&["checkout", "-q", "main"]);
        commit("m1");
        git(&["checkout", "-q", "-b", "promote/0123456789ab", "trunk"]);
        git(&["merge", "-q", "--no-edit", "main"]);
        let promotion = head();
        git(&["checkout", "-q", "main"]);
        commit("m2");
        git(&["merge", "-q", "--squash", "promote/0123456789ab"]);
        git(&["commit", "-q", "-m", "land 1 change(s) from trunk"]);
        let squash = head();
        git(&["checkout", "-q", "trunk"]);
        commit("t2");
        let unsynced = head();
        git(&["merge", "-q", "--no-edit", "main"]);
        let synced = head();
        let pr = Merged {
            head_ref_name: "promote/0123456789ab".into(),
            is_cross_repository: false,
            head_ref_oid: promotion.clone(),
            merged_at: Some("2026-12-01T10:00:00Z".into()),
            merge_commit: Some(MergeCommit {
                oid: squash.clone(),
            }),
        };
        let deadline = Instant::now() + BUDGET;
        let (placed, lost) = promoted(&root, &synced, "trunk", vec![pr.clone()], deadline);
        assert_eq!(placed, vec![promotion], "placed at its own head");
        assert!(!lost, "its squash commit is in the integration history");
        let (total, changes, _, _) = landed(&root, &synced, &squash, &placed, deadline).unwrap();
        assert_eq!(
            (total, changes.len()),
            (1, 1),
            "only t2 is listed, not the promoted t1: {changes:?}"
        );
        let (placed, lost) = promoted(&root, &unsynced, "trunk", vec![pr], deadline);
        assert!(
            placed.is_empty() && lost,
            "a history without the squash commit cannot place the promotion"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_title_takes_the_strongest_conventional_type_of_what_landed() {
        let of = |subjects: &[&str]| {
            let changes: Vec<(String, String)> = subjects
                .iter()
                .map(|s| ("abc".to_owned(), (*s).to_owned()))
                .collect();
            kind(&changes)
        };
        assert_eq!(of(&["docs: a", "fix(cli): b", "test: c"]), "fix");
        assert_eq!(of(&["fix: a", "feat(land)!: b"]), "feat");
        assert_eq!(
            of(&["docs: a", "Merge main into trunk", "Feat: no"]),
            "chore"
        );
        assert_eq!(conventional("feat(scope: broken"), None);
        assert_eq!(conventional("ci: c"), Some("ci"));
    }

    #[test]
    fn only_the_required_checks_decide_and_a_missing_one_waits() {
        let all = checks(
            r#"[{"name":"Linux","status":"COMPLETED","conclusion":"SUCCESS"},
            {"name":"CLA","status":"COMPLETED","conclusion":"FAILURE"}]"#,
        );
        let required: BTreeSet<String> = ["Linux".to_owned()].into();
        assert_eq!(
            not_passed(&deciding(&all, Some(&required))),
            (Vec::new(), false)
        );
        assert!(
            not_passed(&deciding(&all, None)).1,
            "without rules every check decides"
        );
        let more: BTreeSet<String> = ["Linux".to_owned(), "Workflows".to_owned()].into();
        assert_eq!(
            not_passed(&deciding(&all, Some(&more))),
            (vec!["Workflows".to_owned()], false),
            "a required check that hasn't reported is still to come"
        );
    }

    #[test]
    fn only_completed_passing_checks_pass_and_none_at_all_does_not() {
        let passed = r#"[{"name":"Linux","status":"COMPLETED","conclusion":"SUCCESS"},
            {"name":"Docs","status":"COMPLETED","conclusion":"SKIPPED"},
            {"context":"ci/legacy","state":"SUCCESS"}]"#;
        assert_eq!(not_passed(&checks(passed)), (Vec::new(), false));
        let running = r#"[{"name":"Linux","status":"IN_PROGRESS","conclusion":null},
            {"context":"ci/legacy","state":"PENDING"}]"#;
        assert_eq!(
            not_passed(&checks(running)),
            (vec!["Linux".into(), "ci/legacy".into()], false)
        );
        let failed = r#"[{"name":"Linux","status":"IN_PROGRESS"},{"name":"macOS","status":"COMPLETED","conclusion":"FAILURE"}]"#;
        assert_eq!(
            not_passed(&checks(failed)),
            (vec!["Linux".into(), "macOS".into()], true)
        );
        let errored = r#"[{"context":"ci/legacy","state":"ERROR"}]"#;
        assert!(not_passed(&checks(errored)).1);
        let (names, failed) = not_passed(&[]);
        assert_eq!(
            (names.len(), failed),
            (1, false),
            "no check is still waiting, never a pass"
        );
    }

    #[test]
    fn the_body_lists_subjects_as_code_and_each_fixed_issue_once() {
        let changes = vec![
            (
                "abc1234".into(),
                "feat: a @mention\u{7} and **bold**\n\nFixes #12".into(),
            ),
            ("def5678".into(), "fix: b\n\nPart of #9".into()),
        ];
        let (title, body) = text(
            "trunk",
            "main",
            Some("0123456789abcdef0123"),
            &changes,
            2,
            &[12],
            &Batch::new(2, None, 20, 0),
            true,
            false,
        );
        assert_eq!(title, "feat: land 2 change(s) from trunk");
        let block: Vec<&str> = body
            .lines()
            .skip_while(|line| *line != "BEGIN_COMMIT_OVERRIDE")
            .collect();
        assert_eq!(
            block,
            ["BEGIN_COMMIT_OVERRIDE", "fix: b", "END_COMMIT_OVERRIDE"],
            "the conventional subjects, the one with an @ left out"
        );
        assert!(
            body.contains("since the last promotion merged 0123456789ab"),
            "{body}"
        );
        let listed: Vec<&str> = body.lines().filter(|l| l.starts_with("    ")).collect();
        assert_eq!(
            listed,
            [
                "    abc1234 feat: a @mention  and **bold**",
                "    def5678 fix: b"
            ]
        );
        assert_eq!(body.matches("Fixes #").count(), 1);
        assert!(!body.contains("#9"), "Part of names no issue to close");
        let many: Vec<(String, String)> = (0..MAX_LISTED + 5)
            .map(|n| (format!("c{n}"), "s".into()))
            .collect();
        let batch = Batch::new(many.len(), None, 20, 0);
        let (_, body) = text(
            "trunk",
            "main",
            None,
            &many,
            many.len(),
            &[],
            &batch,
            false,
            false,
        );
        assert_eq!(
            body.lines().filter(|l| l.starts_with("    ")).count(),
            MAX_LISTED + 1
        );
        assert!(
            body.contains("    and 5 more") && body.contains("since `main`"),
            "{body}"
        );
    }

    #[test]
    fn a_batch_is_over_only_past_its_limit_and_its_record_does_not_age() {
        let landed = 1_764_410_400_000;
        let at = "2025-11-29T10:00:00+00:00";
        let oldest = || Some(("abc1234".to_owned(), landed, at.to_owned()));
        let at_limit = Batch::new(3, oldest(), 3, landed + 7_200_500);
        assert_eq!((at_limit.over, at_limit.oldest_age_s), (false, Some(7200)));
        let over = Batch::new(4, oldest(), 3, landed + 7_200_500);
        assert!(over.over);
        let record = over.record(4, "trunk");
        assert!(
            record.contains("abc1234") && record.contains(at),
            "{record}"
        );
        assert!(record.contains("max_batch of 3"), "{record}");
        assert!(!at_limit.record(3, "trunk").contains("max_batch"));
        // A later run says the same, so the pull request is not edited.
        let later = Batch::new(4, oldest(), 3, landed + 86_400_000);
        assert_ne!(later.oldest_age_s, over.oldest_age_s);
        assert_eq!(later.record(4, "trunk"), record);
        // A clock behind the landing gives no negative age.
        assert_eq!(Batch::new(1, oldest(), 3, 0).oldest_age_s, Some(0));
        let none = Batch::new(0, None, 3, landed);
        assert_eq!(
            (none.oldest, none.oldest_age_s, none.over),
            (None, None, false)
        );
    }
}
