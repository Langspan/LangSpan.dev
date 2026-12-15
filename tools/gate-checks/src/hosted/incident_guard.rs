use super::ci_main_red::{Fail, field, gh, list, parse, text};

pub const ACTIVE: &str = "main-red";
pub const FOLLOWUP: &str = "main-red-followup";
pub const MARKER: &str = "<!-- main-red-followup -->";
pub const FORMAT: &str = "`Prevented-by: <test path, check or PR>`";

pub struct Issue {
    body: String,
    labels: Vec<String>,
}

fn prevention(body: &str) -> bool {
    body.lines().any(|line| {
        line.strip_prefix("Prevented-by: ")
            .and_then(|rest| rest.chars().next())
            .is_some_and(|first| !first.is_whitespace())
    })
}

impl Issue {
    pub fn read(repo: &str, number: &str) -> Result<Self, Fail> {
        let data = parse(&gh(
            &[
                "issue",
                "view",
                number,
                "--repo",
                repo,
                "--json",
                "body,labels",
            ],
            None,
        )?)?;
        let labels = list(field(&data, "labels")?)?
            .iter()
            .map(|label| Ok(text(field(label, "name")?)?.to_owned()))
            .collect::<Result<_, Fail>>()?;
        Ok(Self {
            body: text(field(&data, "body")?)?.to_owned(),
            labels,
        })
    }

    pub fn has(&self, label: &str) -> bool {
        self.labels.iter().any(|name| name == label)
    }

    pub fn evidence(&self, repo: &str, number: &str) -> Result<Evidence, Fail> {
        let mut result = Evidence {
            prevented: prevention(&self.body),
            notified: false,
        };
        if !result.prevented {
            let endpoint = format!("repos/{repo}/issues/{number}/comments?per_page=100");
            let pages = parse(&gh(&["api", &endpoint, "--paginate", "--slurp"], None)?)?;
            for page in list(&pages)? {
                for comment in list(page)? {
                    let body = text(field(comment, "body")?)?;
                    result.prevented |= prevention(body);
                    result.notified |= body.contains(MARKER);
                }
            }
        }
        Ok(result)
    }
}

pub struct Evidence {
    pub prevented: bool,
    pub notified: bool,
}

fn run(args: &[String]) -> Result<(), &'static str> {
    let invalid = "invalid event input";
    let read = |key| std::env::var(key).map_err(|_| invalid);
    let number = read("ISSUE_NUMBER")?;
    let title = read("ISSUE_TITLE")?;
    let repo = read("REPO")?;
    let labels: Vec<String> = serde_json::from_str(&read("ISSUE_LABELS")?).map_err(|_| invalid)?;
    if !args.is_empty()
        || title.is_empty()
        || number.parse::<u64>().ok().filter(|n| *n > 0).is_none()
        || !number.bytes().all(|b| b.is_ascii_digit())
        || !regex::Regex::new(r"\A[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z")
            .unwrap()
            .is_match(&repo)
    {
        return Err(invalid);
    }
    if title.starts_with("main-red:")
        || title.starts_with("@latest train paused")
        || labels
            .iter()
            .any(|s| matches!(s.as_str(), ACTIVE | FOLLOWUP))
    {
        let evidence = Issue::read(&repo, &number)
            .and_then(|issue| issue.evidence(&repo, &number))
            .map_err(|_| "could not read incident evidence")?;
        if !evidence.prevented {
            let comment = format!(
                "Reopened because this incident has no recorded prevention. Add a {FORMAT} line to the body or a comment before closing."
            );
            gh(
                &[
                    "issue",
                    "reopen",
                    &number,
                    "--repo",
                    &repo,
                    "--comment",
                    &comment,
                ],
                None,
            )
            .map_err(|_| "could not reopen the incident")?;
        }
    }
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    match run(args) {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("incident-guard: {message}");
            2
        }
    }
}
