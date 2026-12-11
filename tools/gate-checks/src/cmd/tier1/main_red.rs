use super::proc::{Failure, capture, words};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const MAIN_RED_SECONDS: u64 = 10;
const MACOS_LOOKBACK: usize = 30;
const ARTIFACT_WORKERS: usize = 8;
const BOTS: [&str; 3] = [
    "app/github-actions",
    "github-actions",
    "github-actions[bot]",
];

#[derive(Clone, Debug)]
pub enum MainRed {
    Open(String),
    Refused(String),
}

impl MainRed {
    pub fn message(&self) -> &str {
        match self {
            MainRed::Open(text) | MainRed::Refused(text) => text,
        }
    }
}

type Checked<T> = Result<T, MainRed>;

fn refused<T>(text: impl Into<String>) -> Checked<T> {
    Err(MainRed::Refused(text.into()))
}

fn took_too_long() -> MainRed {
    MainRed::Refused(format!(
        "the main-red check took over {MAIN_RED_SECONDS}s. Check the network and land again."
    ))
}

fn time_left(deadline: Instant) -> Checked<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(took_too_long());
    }
    Ok(left)
}

fn failed(error: impl std::fmt::Display) -> MainRed {
    MainRed::Refused(format!("the main-red check failed ({error})."))
}

fn run(argv: Vec<String>, deadline: Instant) -> Checked<super::proc::Captured> {
    match capture(&argv, time_left(deadline)?) {
        Ok(out) => Ok(out),
        Err(Failure::TimedOut) => Err(took_too_long()),
        Err(Failure::Io(error)) => Err(failed(format!("{}: {error}", argv[0]))),
    }
}

fn git(deadline: Instant, args: &[&str]) -> Checked<super::proc::Captured> {
    let mut argv = vec!["git".to_owned()];
    argv.extend(words(args));
    run(argv, deadline)
}

fn is_ancestor(deadline: Instant, older: &str, newer: &str) -> Checked<bool> {
    Ok(
        git(deadline, &["merge-base", "--is-ancestor", older, newer])?
            .status
            .success(),
    )
}

fn known(deadline: Instant, commit: &str) -> Checked<Option<String>> {
    let spec = format!("{commit}^{{commit}}");
    let found = git(deadline, &["rev-parse", "--verify", "--quiet", &spec])?;
    Ok(found
        .status
        .success()
        .then(|| found.stdout.trim().to_owned()))
}

fn github_repo(remote: &str, deadline: Instant) -> Checked<String> {
    let result = git(deadline, &["remote", "get-url", "--", remote])?;
    let url = result.stdout.trim().to_owned();
    let pattern =
        regex::Regex::new(r"github\.com[:/]+([^/\s]+)/([^/\s]+?)(?:\.git)?/?$").map_err(failed)?;
    match pattern.captures(&url) {
        Some(found) if result.status.success() => Ok(format!("{}/{}", &found[1], &found[2])),
        _ => {
            let shown = if url.is_empty() {
                "unset"
            } else {
                url.as_str()
            };
            refused(format!(
                "can't tell which GitHub repository remote {remote} ({shown}) is, so the main-red check can't run. Point it at github.com/OWNER/REPO."
            ))
        }
    }
}

fn gh_executable() -> Checked<String> {
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    let fallback = ["/opt/homebrew/bin", "/usr/local/bin"].map(std::path::PathBuf::from);
    for dir in on_path.into_iter().chain(fallback) {
        let candidate = dir.join("gh");
        if executable(&candidate) {
            return Ok(candidate.to_string_lossy().into_owned());
        }
    }
    refused(
        "gh is not installed or not on PATH, so the main-red check can't run. Install GitHub CLI, run `gh auth login`, and land again.",
    )
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn gh_json(repo: &str, deadline: Instant, args: &[String], what: &str) -> Checked<Value> {
    let mut argv = vec![gh_executable()?];
    argv.extend(args.iter().cloned());
    let result = match capture(&argv, time_left(deadline)?) {
        Ok(out) => out,
        Err(Failure::TimedOut) => {
            return refused(format!(
                "gh didn't list {repo}'s {what} within the check's {MAIN_RED_SECONDS}s. Check the network and land again."
            ));
        }
        Err(Failure::Io(error)) => return Err(failed(format!("gh: {error}"))),
    };
    if !result.status.success() {
        let code = result.status.code().unwrap_or(-1);
        let detail = result
            .stderr
            .trim()
            .lines()
            .last()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("exit {code}"));
        return refused(format!(
            "gh couldn't list {repo}'s {what} ({detail}). Run `gh auth status`, fix what it reports, and land again."
        ));
    }
    serde_json::from_str(&result.stdout).or_else(|_| {
        refused(format!(
            "gh's list of {repo}'s {what} is unreadable; land again."
        ))
    })
}

pub struct Issue {
    number: u64,
    title: String,
    url: String,
    reds: Vec<(String, String)>,
}

fn login(value: &Value) -> Option<&str> {
    value.get("author")?.get("login")?.as_str()
}

fn red_reports(issue: &Value) -> Checked<Vec<(String, String)>> {
    let pattern = regex::Regex::new(
        r"(?m)^The (Linux|macOS) checks ended with \w+ on main at \[`[0-9a-f]+`\]\(\S*/commit/([0-9a-f]{40})\)",
    )
    .map_err(failed)?;
    let by_bot = |value: &Value| login(value).is_some_and(|name| BOTS.contains(&name));
    let body = |value: &Value| {
        value
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let mut texts = Vec::new();
    if by_bot(issue) {
        texts.push(body(issue));
    }
    if let Some(comments) = issue.get("comments").and_then(Value::as_array) {
        texts.extend(comments.iter().filter(|c| by_bot(c)).map(body));
    }
    Ok(texts
        .iter()
        .filter_map(|text| pattern.captures(text))
        .map(|found| (found[2].to_owned(), found[1].to_lowercase()))
        .collect())
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn open_main_red(repo: &str, deadline: Instant) -> Checked<Vec<Issue>> {
    let args = words(&[
        "issue",
        "list",
        "-R",
        repo,
        "--state",
        "open",
        "--label",
        "main-red",
        "--limit",
        "20",
        "--json",
        "number,title,url,body,author,comments",
    ]);
    let issues = gh_json(repo, deadline, &args, "main-red issues")?;
    let unreadable = || {
        MainRed::Refused(format!(
            "gh's list of {repo}'s main-red issues is unreadable; land again."
        ))
    };
    let list = issues.as_array().ok_or_else(unreadable)?;
    list.iter()
        .map(|issue| {
            let number = match issue.get("number") {
                Some(Value::Number(n)) => n.as_u64(),
                Some(Value::String(s)) => s.trim().parse().ok(),
                _ => None,
            };
            Ok(Issue {
                number: number.ok_or_else(unreadable)?,
                title: issue
                    .get("title")
                    .and_then(text_of)
                    .ok_or_else(unreadable)?,
                url: issue.get("url").and_then(text_of).ok_or_else(unreadable)?,
                reds: red_reports(issue)?,
            })
        })
        .collect()
}

pub fn repaired(message: &str) -> BTreeSet<u64> {
    regex::Regex::new(r"(?im)^fixes-(?:main|trunk)-red:\s*(?:\S*/issues/|#)(\d+)\s*$")
        .map(|pattern| {
            pattern
                .captures_iter(message)
                .filter_map(|found| found[1].parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn reverted(entry: &str) -> Option<String> {
    regex::Regex::new(r"(?m)^This reverts commit ([0-9a-f]{40})\.")
        .ok()?
        .captures(entry)
        .map(|found| found[1].to_owned())
}

fn linux_floor(repo: &str, deadline: Instant) -> Checked<String> {
    let args = words(&[
        "run",
        "list",
        "-R",
        repo,
        "--branch",
        "main",
        "--limit",
        "100",
        "--json",
        "headSha,status,conclusion",
    ]);
    let runs = gh_json(repo, deadline, &args, "main runs")?;
    let mut order: Vec<String> = Vec::new();
    let mut verdicts: HashMap<String, Vec<bool>> = HashMap::new();
    for run in runs
        .as_array()
        .ok_or_else(|| failed("main runs are not a list"))?
    {
        let field = |name: &str| {
            run.get(name)
                .ok_or_else(|| failed(format!("KeyError: '{name}'")))
        };
        let ok = field("status")? == "completed" && field("conclusion")? == "success";
        let sha = text_of(field("headSha")?).unwrap_or_else(|| "None".to_owned());
        if !verdicts.contains_key(&sha) {
            order.push(sha.clone());
        }
        verdicts.entry(sha).or_default().push(ok);
    }
    let green = order
        .into_iter()
        .find(|sha| verdicts[sha].iter().all(|ok| *ok));
    let found = match green {
        Some(sha) => known(deadline, &sha)?,
        None => None,
    };
    found.map_or_else(
        || {
            refused(format!(
                "no green main run is known here among {repo}'s last 100 main runs, so no revert can be checked. Fetch main and land again."
            ))
        },
        Ok,
    )
}

fn macos_floor(repo: &str, deadline: Instant) -> Checked<String> {
    let args = words(&[
        "run",
        "list",
        "-R",
        repo,
        "--workflow",
        "macos-postmerge.yml",
        "--status",
        "success",
        "--limit",
        &MACOS_LOOKBACK.to_string(),
        "--json",
        "databaseId,status,conclusion",
    ]);
    let runs = gh_json(repo, deadline, &args, "macOS post-merge runs")?;
    let passed: Vec<String> = runs
        .as_array()
        .ok_or_else(|| failed("macOS post-merge runs are not a list"))?
        .iter()
        .filter(|run| {
            run.get("status") == Some(&Value::from("completed"))
                && run.get("conclusion") == Some(&Value::from("success"))
        })
        .filter_map(|run| run.get("databaseId").and_then(text_of))
        .take(MACOS_LOOKBACK)
        .collect();
    let tested = regex::Regex::new(r"^macos-postmerge-([0-9a-f]{40})$").map_err(failed)?;
    for batch in passed.chunks(ARTIFACT_WORKERS) {
        let fetched: Vec<Checked<Value>> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|id| {
                    scope.spawn(move || {
                        let api = vec![
                            "api".to_owned(),
                            format!("repos/{repo}/actions/runs/{id}/artifacts"),
                        ];
                        gh_json(
                            repo,
                            deadline,
                            &api,
                            &format!("macOS post-merge run {id}'s artifacts"),
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| Err(failed("an artifact fetch panicked")))
                })
                .collect()
        });
        for fetch in fetched {
            let listing = fetch?;
            let artifacts = listing
                .get("artifacts")
                .and_then(Value::as_array)
                .ok_or_else(|| failed("KeyError: 'artifacts'"))?;
            for artifact in artifacts {
                let name = artifact.get("name").and_then(text_of).unwrap_or_default();
                if let Some(found) = tested.captures(&name)
                    && known(deadline, &found[1])?.is_some()
                {
                    return Ok(found[1].to_owned());
                }
            }
        }
    }
    refused(format!(
        "none of the newest {MACOS_LOOKBACK} successful macOS post-merge runs of {repo} tested a main commit known here, so no revert of a macOS failure can be checked. Fetch main; if that doesn't help, dispatch macos-postmerge.yml with sha=<a known-green main commit> (`gh workflow run macos-postmerge.yml -R {repo} -f sha=SHA`), wait for it to pass, then land again."
    ))
}

struct Floor {
    running: Mutex<Option<JoinHandle<Checked<String>>>>,
    result: OnceLock<Checked<String>>,
}

impl Floor {
    fn start(work: impl FnOnce() -> Checked<String> + Send + 'static) -> Floor {
        Floor {
            running: Mutex::new(Some(std::thread::spawn(work))),
            result: OnceLock::new(),
        }
    }

    fn get(&self) -> Checked<String> {
        self.result
            .get_or_init(|| {
                let handle = self.running.lock().ok().and_then(|mut slot| slot.take());
                handle
                    .and_then(|h| h.join().ok())
                    .unwrap_or_else(|| Err(failed("a floor lookup stopped")))
            })
            .clone()
    }
}

struct Floors {
    linux: Floor,
    macos: Floor,
}

impl Floors {
    fn of(&self, kind: &str) -> Checked<String> {
        if kind == "macos" {
            self.macos.get()
        } else {
            self.linux.get()
        }
    }
}

fn git_version_at_least(deadline: Instant, wanted: (u64, u64)) -> Checked<bool> {
    let out = git(deadline, &["version"])?;
    let pattern = regex::Regex::new(r"(\d+)\.(\d+)").map_err(failed)?;
    Ok(pattern.captures(&out.stdout).is_some_and(|found| {
        let major = found[1].parse::<u64>().unwrap_or(0);
        let minor = found[2].parse::<u64>().unwrap_or(0);
        (major, minor) >= wanted
    }))
}

fn exact_revert(deadline: Instant, commit: &str, target: &str) -> Checked<bool> {
    let base = format!("--merge-base={target}");
    let ours = format!("{commit}^");
    let theirs = format!("{target}^");
    let rebuilt = git(
        deadline,
        &["merge-tree", "--write-tree", &base, &ours, &theirs],
    )?;
    let spec = format!("{commit}^{{tree}}");
    let tree = git(deadline, &["rev-parse", "--verify", "--quiet", &spec])?;
    let first = rebuilt
        .stdout
        .split('\n')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    Ok(rebuilt.status.success() && tree.status.success() && first == tree.stdout.trim())
}

struct Landing<'a> {
    base: &'a str,
    open: &'a HashMap<u64, &'a Issue>,
    floors: Option<&'a Floors>,
    new_git: bool,
    deadline: Instant,
}

enum Verdict {
    Problem(String),
    Accepted(String, BTreeSet<u64>),
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

fn broke_main(
    landing: &Landing,
    floors: &Floors,
    target: &str,
    reports: &[&(String, String)],
) -> Checked<bool> {
    let deadline = landing.deadline;
    for (red, reporter) in reports {
        let full = known(deadline, red)?;
        let on_main = match &full {
            Some(full) => is_ancestor(deadline, full, landing.base)?,
            None => false,
        };
        let Some(full) = full.filter(|_| on_main) else {
            return refused(format!(
                "the red commit {red} the bot reported isn't on main here. Fetch main and land again."
            ));
        };
        if !is_ancestor(deadline, target, &full)? {
            continue;
        }
        let kinds: Vec<&str> = if reporter.is_empty() {
            vec!["linux", "macos"]
        } else {
            vec![reporter.as_str()]
        };
        for kind in kinds {
            if !is_ancestor(deadline, target, &floors.of(kind)?)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn repair_problem(
    landing: &Landing,
    entry: &str,
    commit: &str,
    parents: usize,
) -> Checked<Verdict> {
    let deadline = landing.deadline;
    let problem = |text: String| Ok(Verdict::Problem(text));
    if parents > 1 {
        return problem("is a merge; a main-red repair must be plain revert commits".into());
    }
    let named: BTreeSet<u64> = repaired(entry)
        .into_iter()
        .filter(|n| landing.open.contains_key(n))
        .collect();
    if named.is_empty() {
        return problem("no `Fixes-main-red` line for an open main-red issue".into());
    }
    let Some(reverted) = reverted(entry) else {
        return problem("isn't a git revert (no `This reverts commit SHA.` line)".into());
    };
    let target = match known(deadline, &reverted)? {
        Some(target) if is_ancestor(deadline, &target, landing.base)? => target,
        _ => {
            return problem(format!(
                "reverts {}, which is not on main",
                short(&reverted)
            ));
        }
    };
    let floors = landing
        .floors
        .ok_or_else(|| failed("no floors were looked up"))?;
    let reports: Vec<&(String, String)> = named
        .iter()
        .flat_map(|n| landing.open[n].reds.iter())
        .collect();
    if !reports.is_empty() {
        if !broke_main(landing, floors, &target, &reports)? {
            let mut before_a_red = false;
            for (red, _) in &reports {
                let full = known(deadline, red)?.unwrap_or_else(|| red.clone());
                if is_ancestor(deadline, &target, &full)? {
                    before_a_red = true;
                    break;
                }
            }
            if !before_a_red {
                return problem(format!(
                    "reverts {}, which isn't at or before a red commit the bot reported",
                    short(&target)
                ));
            }
            return problem(format!(
                "reverts {}, which landed before the last green run of the failing checks",
                short(&target)
            ));
        }
    } else if is_ancestor(deadline, &target, &floors.of("linux")?)? {
        return problem(format!(
            "reverts {}, which landed before main's last green run",
            short(&target)
        ));
    }
    if !landing.new_git {
        return problem("git 2.40+ needed to verify a revert".into());
    }
    if !exact_revert(deadline, commit, &target)? {
        return problem(format!(
            "is not an exact revert of {} (it changes more, less, or resolves a conflict)",
            short(&target)
        ));
    }
    Ok(Verdict::Accepted(target, named))
}

fn declared_repair(repo: &str, issues: &[Issue], base: &str, deadline: Instant) -> Checked<()> {
    let open: HashMap<u64, &Issue> = issues.iter().map(|issue| (issue.number, issue)).collect();
    let range = format!("{base}..HEAD");
    let log = git(
        deadline,
        &["log", "-z", "--format=%H %P%n%s%n%B", &range, "--"],
    )?;
    if !log.status.success() {
        return refused("git couldn't list the landing's commits.");
    }
    let entries: Vec<&str> = log
        .stdout
        .split('\0')
        .filter(|entry| !entry.trim().is_empty())
        .collect();
    let wanted = entries.iter().any(|entry| {
        repaired(entry).iter().any(|n| open.contains_key(n)) && reverted(entry).is_some()
    });
    let floors = wanted.then(|| {
        let (linux_repo, macos_repo) = (repo.to_owned(), repo.to_owned());
        Floors {
            linux: Floor::start(move || linux_floor(&linux_repo, deadline)),
            macos: Floor::start(move || macos_floor(&macos_repo, deadline)),
        }
    });
    let new_git = if wanted {
        git_version_at_least(deadline, (2, 40))?
    } else {
        true
    };
    let landing = Landing {
        base,
        open: &open,
        floors: floors.as_ref(),
        new_git,
        deadline,
    };
    let mut problems = Vec::new();
    let mut accepted = Vec::new();
    for entry in &entries {
        let (head, rest) = entry.split_once('\n').unwrap_or((entry, ""));
        let mut ids = head.split_whitespace();
        let commit = ids.next().unwrap_or("").to_owned();
        let parents = ids.count();
        let subject = rest.split('\n').next().unwrap_or("");
        let label = format!("{} {subject}", short(&commit));
        match repair_problem(&landing, entry, &commit, parents)? {
            Verdict::Problem(text) => problems.push(format!("{label}: {text}")),
            Verdict::Accepted(target, named) => accepted.push((commit, target, named)),
        }
    }
    if !problems.is_empty() || entries.is_empty() {
        let listed = issues
            .iter()
            .map(|i| format!("#{} {} ({})", i.number, i.title, i.url))
            .collect::<Vec<_>>()
            .join("; ");
        let first = issues.first().map_or(0, |i| i.number);
        let refused_commits = if problems.is_empty() {
            "none (the landing is empty)".to_owned()
        } else {
            problems.join("; ")
        };
        return Err(MainRed::Open(format!(
            "main is red: {repo} has an open main-red issue: {listed}. Until it closes, only a revert (an exact `git revert`) of a commit that broke main may land, each commit with the line `Fixes-main-red: #{first}`. A repair that isn't such a revert needs the owner's explicit approval. Refused commits: {refused_commits}"
        )));
    }
    for (commit, target, named) in accepted {
        let issues = named
            .iter()
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "land-gate: MAIN-RED REPAIR: {} reverts {} for {issues}",
            short(&commit),
            short(&target)
        );
    }
    Ok(())
}

pub fn check(remote: &str, base: &str) -> Checked<()> {
    println!("land-gate: main-red check (limit {MAIN_RED_SECONDS}s)");
    let start = Instant::now();
    let deadline = start + Duration::from_secs(MAIN_RED_SECONDS);
    let repo = github_repo(remote, deadline)?;
    let issues = open_main_red(&repo, deadline)?;
    if !issues.is_empty() {
        declared_repair(&repo, &issues, base, deadline)?;
    }
    println!(
        "land-gate: main-red check passed in {:.2}s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
