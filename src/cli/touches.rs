use crate::process::bounded::{BoundedOutput, Capture, Environment, RunError, run_program};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

const VERSION: u64 = 2;
const AGENT_MARKER: &str = "Generated with [Claude Code]";
const AGENT_EMAILS: &[&str] = &["noreply@anthropic.com"];
const NEEDS_OWNER: &str = "needs-owner";
const DEFAULT_LIMIT: u64 = 500;
const MAX_LIMIT: u64 = 1000;
const MAX_RECORD_BYTES: u64 = 64 * 1024 * 1024;
const GH_TIMEOUT: Duration = Duration::from_secs(300);
const KINDS: [&str; 6] = [
    "merge",
    "approval",
    "review",
    "comment",
    "commit",
    "needs-owner",
];
const PR_FIELDS: &str =
    "number,mergedAt,mergedBy,labels,closingIssuesReferences,reviews,comments,commits";
const CONFOUNDERS: &str = "These counts reflect the whole process (LangSpan plus planning, reservations and the merge queue), not LangSpan alone. The controlled comparison is #172.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    needs_owner_issues: Vec<i64>,
    pulls: Vec<Pull>,
    version: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Pull {
    closes: Vec<i64>,
    comments: Vec<Comment>,
    commits: Vec<CommitEntry>,
    labels: Vec<String>,
    merged_at: String,
    merged_by: String,
    number: i64,
    reviews: Vec<Review>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Review {
    agent: bool,
    author: String,
    state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Comment {
    agent: bool,
    author: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CommitEntry {
    agent: bool,
    authors: Vec<String>,
    merge: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Counts {
    merge: u64,
    approval: u64,
    review: u64,
    comment: u64,
    commit: u64,
    needs_owner: u64,
}

impl Counts {
    fn values(self) -> [u64; 6] {
        [
            self.merge,
            self.approval,
            self.review,
            self.comment,
            self.commit,
            self.needs_owner,
        ]
    }

    fn add(&mut self, other: Counts) {
        self.merge += other.merge;
        self.approval += other.approval;
        self.review += other.review;
        self.comment += other.comment;
        self.commit += other.commit;
        self.needs_owner += other.needs_owner;
    }

    fn total(self) -> u64 {
        self.values().iter().sum()
    }
}

pub(super) fn command(
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<String, crate::Error> {
    let repo = options.remove("--repo");
    let from = options.remove("--from");
    let people: Vec<String> = options
        .remove("--person")
        .ok_or("`report touches` needs --person LOGIN, once for each person whose actions count")?
        .split('\n')
        .map(str::to_owned)
        .collect();
    let since = options.remove("--since");
    let limit = match options.remove("--limit") {
        Some(limit) => limit.parse().map_err(|_| "--limit must be an integer")?,
        None => DEFAULT_LIMIT,
    };
    let save = options.remove("--save");
    crate::cli::options::no_unused_options(options)?;
    if json {
        return Err(
            "`report touches` prints Markdown; --save FILE keeps what it read as JSON".into(),
        );
    }
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(format!("--limit must be from 1 to {MAX_LIMIT}").into());
    }
    if since.as_deref().is_some_and(|since| !valid_date(since)) {
        return Err("--since must be a date, YYYY-MM-DD".into());
    }
    let (record, described, shown) = match (repo, from) {
        (Some(repo), None) => {
            let (record, truncated) = fetch(Path::new("gh"), &repo, since.as_deref(), limit)?;
            let mut described =
                format!("GitHub {repo}, {} merged pull requests", record.pulls.len());
            if let Some(since) = &since {
                described.push_str(&format!(" since {since}"));
            }
            if truncated {
                described.push_str(&format!(" (the newest {limit} only)"));
            }
            if let Some(save) = &save {
                std::fs::write(save, saved_text(&record)?)
                    .map_err(|error| format!("cannot write {save}: {error}"))?;
            }
            (record, described, format!("gh's answer for {repo}"))
        }
        (None, Some(from)) => {
            let record = load(Path::new(&from))?;
            let described = format!(
                "recorded file {from}, {} merged pull requests",
                record.pulls.len()
            );
            (record, described, from)
        }
        _ => return Err("give one of --repo OWNER/NAME or --from FILE".into()),
    };
    render(&record, &people, &described)
        .map_err(|error| format!("{shown} has an unexpected shape ({error}); read it again").into())
}

fn shape(what: &str) -> crate::Error {
    format!("expected {what}").into()
}

fn login(actor: Option<&Value>) -> Result<String, crate::Error> {
    match actor {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::Object(fields)) => Ok(fields
            .get("login")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()),
        Some(_) => Err(shape("an actor object")),
    }
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], crate::Error> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(shape(&format!("{key} as a list"))),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn agent_text(value: &Value) -> bool {
    text(value, "body").contains(AGENT_MARKER)
}

fn number(value: &Value, what: &str) -> Result<i64, crate::Error> {
    value
        .get("number")
        .and_then(Value::as_i64)
        .ok_or_else(|| shape(what))
}

fn local_closes(pull: &Value, repo: &str) -> Result<Vec<i64>, crate::Error> {
    let mut numbers = Vec::new();
    for issue in list(pull, "closingIssuesReferences")? {
        let place = issue.get("repository").unwrap_or(&Value::Null);
        let owner = login(place.get("owner"))?;
        let name = text(place, "name");
        if format!("{owner}/{name}").to_lowercase() == repo.to_lowercase() {
            numbers.push(number(issue, "an issue number")?);
        }
    }
    numbers.sort_unstable();
    Ok(numbers)
}

fn commit_entry(commit: &Value) -> Result<CommitEntry, crate::Error> {
    let authors = list(commit, "authors")?;
    let mut logins = BTreeSet::new();
    for author in authors {
        let name = login(Some(author))?;
        if !name.is_empty() {
            logins.insert(name);
        }
    }
    Ok(CommitEntry {
        authors: logins.into_iter().collect(),
        agent: authors
            .iter()
            .any(|author| AGENT_EMAILS.contains(&text(author, "email"))),
        merge: text(commit, "messageHeadline").starts_with("Merge "),
    })
}

fn pull_entry(pull: &Value, repo: &str) -> Result<Pull, crate::Error> {
    let mut labels = list(pull, "labels")?
        .iter()
        .map(|label| {
            label
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| shape("a label name"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    labels.sort();
    Ok(Pull {
        number: number(pull, "a pull request number")?,
        merged_at: pull
            .get("mergedAt")
            .and_then(Value::as_str)
            .ok_or_else(|| shape("mergedAt"))?
            .to_owned(),
        merged_by: login(pull.get("mergedBy"))?,
        labels,
        closes: local_closes(pull, repo)?,
        reviews: list(pull, "reviews")?
            .iter()
            .map(|review| {
                Ok(Review {
                    author: login(review.get("author"))?,
                    state: review
                        .get("state")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    agent: agent_text(review),
                })
            })
            .collect::<Result<_, crate::Error>>()?,
        comments: list(pull, "comments")?
            .iter()
            .map(|comment| {
                Ok(Comment {
                    author: login(comment.get("author"))?,
                    agent: agent_text(comment),
                })
            })
            .collect::<Result<_, crate::Error>>()?,
        commits: list(pull, "commits")?
            .iter()
            .map(commit_entry)
            .collect::<Result<_, _>>()?,
    })
}

fn normalize(
    pulls: &Value,
    needs_owner_issues: &[i64],
    repo: &str,
) -> Result<Record, crate::Error> {
    let mut recorded = pulls
        .as_array()
        .ok_or_else(|| shape("a list of pull requests"))?
        .iter()
        .map(|pull| pull_entry(pull, repo))
        .collect::<Result<Vec<_>, _>>()?;
    recorded.sort_by(|a, b| (&a.merged_at, a.number).cmp(&(&b.merged_at, b.number)));
    let mut issues = needs_owner_issues.to_vec();
    issues.sort_unstable();
    Ok(Record {
        version: VERSION,
        needs_owner_issues: issues,
        pulls: recorded,
    })
}

fn lowered(people: &[String]) -> BTreeSet<String> {
    people.iter().map(|person| person.to_lowercase()).collect()
}

fn touches(pull: &Pull, people: &[String], needs_owner_issues: &[i64]) -> Counts {
    let people = lowered(people);
    let named = |login: &str| people.contains(&login.to_lowercase());
    let mut count = Counts::default();
    if named(&pull.merged_by) {
        count.merge = 1;
    }
    for review in pull
        .reviews
        .iter()
        .filter(|review| named(&review.author) && !review.agent)
    {
        if review.state.as_deref() == Some("APPROVED") {
            count.approval += 1;
        } else {
            count.review += 1;
        }
    }
    count.comment = pull
        .comments
        .iter()
        .filter(|comment| named(&comment.author) && !comment.agent)
        .count() as u64;
    count.commit = pull
        .commits
        .iter()
        .filter(|commit| {
            !commit.agent && !commit.merge && commit.authors.iter().any(|author| named(author))
        })
        .count() as u64;
    if pull.labels.iter().any(|label| label == NEEDS_OWNER)
        || pull
            .closes
            .iter()
            .any(|issue| needs_owner_issues.contains(issue))
    {
        count.needs_owner = 1;
    }
    count
}

fn valid_date(text: &str) -> bool {
    super::ledger::civil(text).is_some_and(|(_, _, _, rest)| rest.is_empty())
}

fn week(merged_at: &str) -> Result<String, crate::Error> {
    let at_s = merged_at
        .strip_suffix('Z')
        .filter(|bare| bare.len() == 19)
        .and(super::ledger::instant(merged_at))
        .ok_or_else(|| format!("{merged_at:?} is not a time like 2026-11-23T07:35:49Z"))?;
    let days = at_s.div_euclid(86_400);
    let thursday = days - (days + 3).rem_euclid(7) + 3;
    let (iso_year, _, _) = crate::time::clock::civil_from_days(thursday);
    let january_4 = crate::time::clock::days_from_civil(iso_year, 1, 4);
    let first_thursday = january_4 - (january_4 + 3).rem_euclid(7) + 3;
    Ok(format!(
        "{iso_year}-W{:02}",
        (thursday - first_thursday) / 7 + 1
    ))
}

fn per_change(total: u64, merged: u64) -> String {
    if merged == 0 {
        "-".to_owned()
    } else {
        format!("{:.2}", total as f64 / merged as f64)
    }
}

fn row(label: &str, merged: u64, count: Counts) -> String {
    let mut cells = vec![
        label.to_owned(),
        merged.to_string(),
        count.total().to_string(),
        per_change(count.total(), merged),
    ];
    cells.extend(count.values().iter().map(u64::to_string));
    format!("| {} |", cells.join(" | "))
}

fn render(record: &Record, people: &[String], source: &str) -> Result<String, crate::Error> {
    let mut weeks: BTreeMap<String, (u64, Counts)> = BTreeMap::new();
    let mut changes = Vec::new();
    for pull in &record.pulls {
        let count = touches(pull, people, &record.needs_owner_issues);
        let entry = weeks.entry(week(&pull.merged_at)?).or_default();
        entry.0 += 1;
        entry.1.add(count);
        changes.push((pull, count));
    }
    let head = |first: &str| {
        format!(
            "| {first} | merged | touches | per change | {} |",
            KINDS.join(" | ")
        )
    };
    let rule = format!("|{}", " --- |".repeat(4 + KINDS.len()));
    let mut lines = vec![
        "# Person-touches per merged change".to_owned(),
        String::new(),
        format!(
            "Source: {source}. People: {}.",
            lowered(people).into_iter().collect::<Vec<_>>().join(", ")
        ),
        String::new(),
        CONFOUNDERS.to_owned(),
        String::new(),
        "## By week (UTC)".to_owned(),
        String::new(),
        head("week"),
        rule.clone(),
    ];
    let mut grand = Counts::default();
    for (label, (merged, totals)) in &weeks {
        lines.push(row(label, *merged, *totals));
        grand.add(*totals);
    }
    lines.push(row("all", changes.len() as u64, grand));
    lines.extend([
        String::new(),
        "## By change".to_owned(),
        String::new(),
        head("pull request"),
        rule,
    ]);
    for (pull, count) in changes {
        let date = pull.merged_at.get(..10).unwrap_or(&pull.merged_at);
        lines.push(row(&format!("#{} ({date})", pull.number), 1, count));
    }
    Ok(lines.join("\n") + "\n")
}

fn gh(program: &Path, args: &[&str]) -> Result<Value, crate::Error> {
    let output = run_program(
        program,
        args,
        Environment::default(),
        Instant::now() + GH_TIMEOUT,
        Capture::Complete(usize::try_from(MAX_RECORD_BYTES)?),
        Capture::Tail(64 * 1024),
    );
    let (status, stdout, stderr) = match output {
        Err(RunError::Spawn(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("gh is not on PATH; install the GitHub CLI and run `gh auth login`".into());
        }
        Err(error) => return Err(std::io::Error::from(error).into()),
        Ok(BoundedOutput::TimedOut { .. }) => {
            return Err(format!(
                "gh gave no answer in {} seconds; check the network and try again",
                GH_TIMEOUT.as_secs()
            )
            .into());
        }
        Ok(BoundedOutput::Exited {
            status,
            stdout,
            stderr,
        }) => (status, stdout, stderr),
    };
    if !status.success() {
        return Err(format!(
            "gh {} failed: {}; check the repository name and `gh auth status`",
            args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
            String::from_utf8_lossy(&stderr).trim()
        )
        .into());
    }
    if stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Array(Vec::new()));
    }
    Ok(serde_json::from_slice(&stdout)?)
}

fn fetch(
    program: &Path,
    repo: &str,
    since: Option<&str>,
    limit: u64,
) -> Result<(Record, bool), crate::Error> {
    let limit_text = limit.to_string();
    let search = since.map(|since| format!("merged:>={since}"));
    let mut args = vec![
        "pr",
        "list",
        "--repo",
        repo,
        "--state",
        "merged",
        "--limit",
        &limit_text,
    ];
    if let Some(search) = &search {
        args.extend(["--search", search]);
    }
    args.extend(["--json", PR_FIELDS]);
    let pulls = gh(program, &args)?;
    let max = MAX_LIMIT.to_string();
    let issues = gh(
        program,
        &[
            "issue",
            "list",
            "--repo",
            repo,
            "--state",
            "all",
            "--label",
            NEEDS_OWNER,
            "--limit",
            &max,
            "--json",
            "number",
        ],
    )?;
    let unexpected = |error: crate::Error| -> crate::Error {
        format!("gh's answer for {repo} has an unexpected shape ({error}); read it again").into()
    };
    let numbers = issues
        .as_array()
        .ok_or_else(|| unexpected(shape("a list of issues")))?
        .iter()
        .map(|issue| number(issue, "an issue number").map_err(unexpected))
        .collect::<Result<Vec<_>, _>>()?;
    let count = pulls.as_array().map_or(0, Vec::len) as u64;
    let record = normalize(&pulls, &numbers, repo).map_err(unexpected)?;
    Ok((record, count >= limit))
}

fn load(path: &Path) -> Result<Record, crate::Error> {
    use std::io::Read;
    let shown = path.display();
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_RECORD_BYTES + 1).read_to_end(&mut data))
        .map_err(|error| format!("cannot read {shown}: {error}"))?;
    if data.len() as u64 > MAX_RECORD_BYTES {
        return Err(format!(
            "{shown} is over the {MAX_RECORD_BYTES}-byte bound; check what wrote it"
        )
        .into());
    }
    let value: Value =
        serde_json::from_slice(&data).map_err(|error| format!("{shown} is not JSON: {error}"))?;
    if value.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(format!(
            "{shown} is not a version {VERSION} record; save it again with --save"
        )
        .into());
    }
    serde_json::from_value(value)
        .map_err(|error| format!("{shown} has an unexpected shape ({error}); read it again").into())
}

fn saved_text(record: &Record) -> Result<String, crate::Error> {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    record.serialize(&mut serializer)?;
    out.push(b'\n');
    Ok(String::from_utf8(out)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/person-touches")
    }

    fn fixture(name: &str) -> Value {
        serde_json::from_slice(&std::fs::read(fixtures().join(name)).unwrap()).unwrap()
    }

    fn recorded() -> Record {
        let issues: Vec<i64> = fixture("gh-issue-list.json")
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue.get("number").and_then(Value::as_i64).unwrap())
            .collect();
        normalize(&fixture("gh-pr-list.json"), &issues, "o/r").unwrap()
    }

    fn people(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn counts_for(number: i64, names: &[&str]) -> [u64; 6] {
        let record = recorded();
        let pull = record
            .pulls
            .iter()
            .find(|pull| pull.number == number)
            .unwrap();
        touches(pull, &people(names), &record.needs_owner_issues).values()
    }

    fn counts(number: i64) -> [u64; 6] {
        counts_for(number, &["alice", "bob"])
    }

    #[test]
    fn a_merge_and_a_person_comment_count_but_agent_and_bot_comments_do_not() {
        assert_eq!(counts(101), [1, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn an_approval_a_manual_commit_and_a_closed_needs_owner_issue_count() {
        assert_eq!(counts(102), [1, 1, 0, 0, 1, 1]);
    }

    #[test]
    fn a_bot_merge_and_an_agent_commit_do_not_count_but_a_label_and_a_review_do() {
        assert_eq!(counts(103), [0, 0, 1, 0, 0, 1]);
    }

    #[test]
    fn only_the_given_people_are_counted() {
        assert_eq!(counts_for(102, &["bob"]).iter().sum::<u64>(), 2);
        assert_eq!(counts_for(102, &["carol"]), [0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn only_a_closed_issue_in_the_same_repository_is_matched_against_needs_owner() {
        let closing = |owner: &str, name: &str| {
            let pull = json!([{"number": 1, "mergedAt": "2026-11-23T07:35:49Z", "closingIssuesReferences": [
                {"number": 90, "repository": {"name": name, "owner": {"login": owner}}}
            ]}]);
            let record = normalize(&pull, &[90], "o/r").unwrap();
            let pull = record.pulls.first().unwrap();
            (
                pull.closes.clone(),
                touches(pull, &people(&["alice"]), &[90]).needs_owner,
            )
        };
        assert_eq!(closing("other", "r"), (vec![], 0));
        assert_eq!(closing("o", "other"), (vec![], 0));
        assert_eq!(closing("O", "R"), (vec![90], 1));
    }

    #[test]
    fn logins_match_whatever_their_capitalization() {
        assert_eq!(counts_for(101, &["Alice"]), counts_for(101, &["alice"]));
        assert_eq!(counts_for(101, &["ALICE"]).iter().sum::<u64>(), 2);
        let mut record = recorded();
        for pull in &mut record.pulls {
            pull.merged_by = pull.merged_by.to_uppercase();
            for review in &mut pull.reviews {
                review.author = review.author.to_uppercase();
            }
            for comment in &mut pull.comments {
                comment.author = comment.author.to_uppercase();
            }
            for commit in &mut pull.commits {
                commit.authors = commit.authors.iter().map(|a| a.to_uppercase()).collect();
            }
        }
        assert_eq!(
            render(&record, &people(&["Bob", "alice"]), "s").unwrap(),
            render(&recorded(), &people(&["bob", "alice"]), "s").unwrap()
        );
    }

    #[test]
    fn the_recorded_form_keeps_no_text_and_is_in_merge_order() {
        let record = recorded();
        let text = saved_text(&record).unwrap();
        for body in [
            "@codex review",
            "Rename it first",
            "Generated with",
            "edge case",
            "example.com",
        ] {
            assert!(!text.contains(body), "{body} in {text}");
        }
        let order: Vec<i64> = record.pulls.iter().map(|pull| pull.number).collect();
        assert_eq!(order, [101, 102, 103]);
    }

    #[test]
    fn the_report_matches_its_golden_file() {
        let text = render(
            &recorded(),
            &people(&["bob", "alice"]),
            "recorded file r.json, 3 merged pull requests",
        )
        .unwrap();
        let golden = std::fs::read_to_string(fixtures().join("report.md")).unwrap();
        assert_eq!(text, golden);
    }

    #[test]
    fn iso_weeks_cross_the_year_in_utc() {
        assert_eq!(week("2026-12-31T23:59:59Z").unwrap(), "2026-W53");
        assert_eq!(week("2027-01-04T00:00:00Z").unwrap(), "2027-W01");
        assert_eq!(week("2027-01-03T23:59:59Z").unwrap(), "2026-W53");
        assert_eq!(week("2024-12-30T00:00:00Z").unwrap(), "2025-W01");
        for bad in [
            "May",
            "2026-02-30T00:00:00Z",
            "2026-12-31T23:59:59+00:00",
            "2026-12-31T23:59:59.5Z",
        ] {
            assert!(week(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn no_merged_change_has_no_ratio() {
        let empty = Record {
            version: VERSION,
            needs_owner_issues: vec![],
            pulls: vec![],
        };
        let text = render(&empty, &people(&["alice"]), "s").unwrap();
        assert!(text.contains("| all | 0 | 0 | - |"), "{text}");
    }

    #[test]
    fn a_saved_record_replays_to_the_same_record() {
        let record = recorded();
        let saved = saved_text(&record).unwrap();
        assert!(
            saved.starts_with("{\n \"needs_owner_issues\": ["),
            "{saved}"
        );
        let loaded: Record = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded, record);
        assert!(valid_date("2026-11-01"));
        assert!(!valid_date("2026-11-31"));
        assert!(!valid_date("2026-11-01T00:00:00Z"));
    }
}
