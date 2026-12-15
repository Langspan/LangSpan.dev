mod child;
mod report;

use std::cell::RefCell;
use std::path::PathBuf;

use serde_json::Value;

use super::incident_guard::{ACTIVE as LABEL, FOLLOWUP, FORMAT, Issue, MARKER};
pub(super) use child::gh;

const RERUN_WORKFLOW: &str = "rerun-failed.yml";

pub enum Fail {
    Caught(String),
    Crash(String),
}

pub struct Ctx {
    platform: String,
    result: String,
    run_id: String,
    workflow: String,
    tested_sha: String,
    repo: String,
    server_url: String,
    dry_run: bool,
    scripts: PathBuf,
    escape: RefCell<Option<Vec<String>>>,
}

fn quoted(key: &str) -> String {
    crate::py::repr(key)
}

pub fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Fail> {
    match value {
        Value::Object(map) => map.get(key).ok_or_else(|| Fail::Caught(quoted(key))),
        Value::Array(_) => Err(Fail::Crash(
            "TypeError: list indices must be integers or slices, not str".into(),
        )),
        other => Err(Fail::Crash(format!(
            "TypeError: '{}' object is not subscriptable",
            type_name(other)
        ))),
    }
}

pub fn get<'a>(value: &'a Value, key: &str) -> Result<Option<&'a Value>, Fail> {
    match value {
        Value::Object(map) => Ok(map.get(key)),
        other => Err(Fail::Crash(format!(
            "AttributeError: '{}' object has no attribute 'get'",
            type_name(other)
        ))),
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub fn pystr(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn text(value: &Value) -> Result<&str, Fail> {
    value
        .as_str()
        .ok_or_else(|| Fail::Crash(format!("TypeError: expected str, got {}", type_name(value))))
}

pub fn list(value: &Value) -> Result<&Vec<Value>, Fail> {
    value.as_array().ok_or_else(|| {
        Fail::Crash(format!(
            "TypeError: expected list, got {}",
            type_name(value)
        ))
    })
}

pub fn prefix(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

pub fn parse(text: &str) -> Result<Value, Fail> {
    serde_json::from_str(text).map_err(|e| Fail::Caught(e.to_string()))
}

impl Ctx {
    pub fn api(&self, path: &str) -> Result<Value, Fail> {
        parse(&gh(&["api", path], None)?)
    }

    pub fn say(&self, text: &str) -> Result<(), Fail> {
        println!("{text}");
        super::flaky_tests::append("GITHUB_STEP_SUMMARY", &format!("{text}\n")).map_err(Fail::Crash)
    }

    pub fn tested(&self, run: &Value) -> Result<String, Fail> {
        if !self.tested_sha.is_empty() {
            return Ok(self.tested_sha.clone());
        }
        Ok(pystr(field(run, "head_sha")?))
    }

    fn open_issue(&self, title: &str) -> Result<Option<i64>, Fail> {
        let search = format!("\"{title}\" in:title");
        let issues = parse(&gh(
            &[
                "issue",
                "list",
                "--repo",
                &self.repo,
                "--state",
                "open",
                "--search",
                &search,
                "--json",
                "number,title",
                "--limit",
                "20",
            ],
            None,
        )?)?;
        let mut numbers = Vec::new();
        for issue in list(&issues)? {
            if field(issue, "title")?.as_str() == Some(title) {
                let number = field(issue, "number")?;
                numbers.push(
                    number
                        .as_i64()
                        .ok_or_else(|| Fail::Crash(format!("TypeError: issue number {number}")))?,
                );
            }
        }
        Ok(numbers.into_iter().min())
    }

    fn request_rerun(&self, run: &Value, job: &Value, line: &str) -> Result<Option<String>, Fail> {
        let id = pystr(field(run, "id")?);
        let why = format!(
            "every test passed and {} failed on GitHub's infrastructure: `{}`",
            report::inline(&pystr(field(job, "name")?)),
            report::inline(line)
        );
        if self.dry_run {
            self.say(&format!(
                "Dry run: would rerun the failed jobs of run {id} once: {why}"
            ))?;
            return Ok(None);
        }
        let run_id = format!("run_id={id}");
        match gh(
            &[
                "workflow",
                "run",
                RERUN_WORKFLOW,
                "--repo",
                &self.repo,
                "--ref",
                "main",
                "-f",
                &run_id,
            ],
            None,
        ) {
            Ok(_) => {}
            Err(Fail::Caught(e)) => {
                return Ok(Some(format!(
                    "Could not request a rerun of the failed jobs: {}",
                    report::inline(&e)
                )));
            }
            Err(e) => return Err(e),
        }
        self.say(&format!(
            "Asked {RERUN_WORKFLOW} to rerun the failed jobs of run {id} once, so no issue is opened: {why}. The rerun reports again, and opens the issue if it fails too."
        ))?;
        Ok(None)
    }

    fn ensure_label(&self, label: &str) -> Result<(), Fail> {
        let (color, description) = if label == FOLLOWUP {
            ("FBCA04", "Main is green and prevention is pending")
        } else {
            ("B60205", "A check is failing on main")
        };
        gh(
            &[
                "label",
                "create",
                label,
                "--repo",
                &self.repo,
                "--force",
                "--color",
                color,
                "--description",
                description,
            ],
            None,
        )?;
        Ok(())
    }

    fn relabel(&self, issue: &Issue, number: &str, add: &str, remove: &str) -> Result<(), Fail> {
        if issue.has(add) && !issue.has(remove) {
            return Ok(());
        }
        let mut args = vec!["issue", "edit", number, "--repo", &self.repo];
        if !issue.has(add) {
            self.ensure_label(add)?;
            args.extend(["--add-label", add]);
        }
        if issue.has(remove) {
            args.extend(["--remove-label", remove]);
        }
        gh(&args, None)?;
        Ok(())
    }

    fn followup(&self, issue: &Issue, number: &str, notified: bool) -> Result<(), Fail> {
        if self.dry_run {
            return self.say(&format!(
                "Dry run: would keep #{number} open for prevention with the {FOLLOWUP} label."
            ));
        }
        self.relabel(issue, number, FOLLOWUP, LABEL)?;
        if !notified {
            let body = format!(
                "Main is green again. This issue stays open until someone adds a {FORMAT} line naming what now stops this class of failure. Closing it without that line reopens it. {MARKER}"
            );
            gh(
                &[
                    "issue", "comment", number, "--repo", &self.repo, "--body", &body,
                ],
                None,
            )?;
        }
        self.say(&format!(
            "Main is green. #{number} remains open for prevention."
        ))
    }

    fn run(&self) -> Result<(), Fail> {
        let platform = &self.platform;
        let title = format!("main-red: {platform} checks failing on main");
        let red = matches!(self.result.as_str(), "failure" | "cancelled");
        if !red && self.result != "success" {
            return self.say(&format!(
                "The {platform} check ended with '{}': nothing to report.",
                self.result
            ));
        }
        let run = self.api(&format!("repos/{}/actions/runs/{}", self.repo, self.run_id))?;
        let number = self.open_issue(&title)?;
        if !red {
            let Some(number) = number else {
                return self.say(&format!(
                    "{platform} is green and no main-red issue is open."
                ));
            };
            let issue = Issue::read(&self.repo, &number.to_string())?;
            let evidence = issue.evidence(&self.repo, &number.to_string())?;
            if !evidence.prevented {
                return self.followup(&issue, &number.to_string(), evidence.notified);
            }
            let comment = format!(
                "{platform} is green on main again at {}: {}. Closing.",
                self.tested(&run)?,
                pystr(field(&run, "html_url")?)
            );
            if self.dry_run {
                return self.say(&format!("Dry run: would close #{number} with: {comment}"));
            }
            gh(
                &[
                    "issue",
                    "close",
                    &number.to_string(),
                    "--repo",
                    &self.repo,
                    "--comment",
                    &comment,
                ],
                None,
            )?;
            return self.say(&format!("Closed #{number}."));
        }
        let mut recurrence = false;
        if let Some(number) = number {
            let number = number.to_string();
            let issue = Issue::read(&self.repo, &number)?;
            recurrence = !issue.has(LABEL);
            if !self.dry_run {
                self.relabel(&issue, &number, LABEL, FOLLOWUP)?;
            }
        }
        let (mut body, infra) = report::red_report(self, &run)?;
        if !recurrence
            && let Some((job, line)) = infra
            && report::attempt(&run)? == 1
            && self.workflow == "check.yml"
        {
            match self.request_rerun(&run, &job, &line)? {
                None => return Ok(()),
                Some(note) => body.push_str(&format!("\n{note}\n")),
            }
        }
        if self.dry_run {
            let action = match number {
                Some(n) => format!("comment on #{n}"),
                None => format!("open \"{title}\" labelled {LABEL}"),
            };
            return self.say(&format!(
                "Dry run: would {action} with this body:\n\n{body}"
            ));
        }
        match number {
            None => {
                self.ensure_label(LABEL)?;
                let url = gh(
                    &[
                        "issue",
                        "create",
                        "--repo",
                        &self.repo,
                        "--title",
                        &title,
                        "--label",
                        LABEL,
                        "--body-file",
                        "-",
                    ],
                    Some(&body),
                )?;
                self.say(&format!("Opened {}", crate::py::strip(&url)))
            }
            Some(n) => {
                gh(
                    &[
                        "issue",
                        "comment",
                        &n.to_string(),
                        "--repo",
                        &self.repo,
                        "--body-file",
                        "-",
                    ],
                    Some(&body),
                )?;
                self.say(&format!("Commented on #{n}."))
            }
        }
    }
}

fn env(name: &str, pattern: &str) -> Result<String, String> {
    let value = std::env::var(name).unwrap_or_default();
    let full = regex::Regex::new(&format!(r"\A(?:{pattern})\z")).expect("a valid pattern");
    if full.is_match(&value) {
        Ok(value)
    } else {
        Err(format!(
            "ci-main-red: {name}={} is not valid; the main-red jobs set it",
            crate::py::repr(&value)
        ))
    }
}

fn context() -> Result<Ctx, String> {
    let platform = env("PLATFORM", "Linux|macOS")?;
    let result = env("RESULT", "[a-z_]*")?;
    let run_id = env("RUN_ID", "[0-9]+")?;
    let workflow = env("WORKFLOW", r"(check|macos-postmerge)\.yml|")?;
    let tested_sha = env("TESTED_SHA", "[0-9a-f]{40}|")?;
    let repo = env("REPO", "[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")?;
    let server_url = env("SERVER_URL", "https://[A-Za-z0-9.-]+")?;
    let dry_run = env("DRY_RUN", "true|false")? == "true";
    let root = std::env::var_os("LANGSPAN_GATE_CHECKS_POLICY")
        .filter(|r| !r.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = std::path::absolute(&root).unwrap_or(root);
    Ok(Ctx {
        platform,
        result,
        run_id,
        workflow: if workflow.is_empty() {
            "check.yml".into()
        } else {
            workflow
        },
        tested_sha,
        repo,
        server_url,
        dry_run,
        scripts: root.join("scripts"),
        escape: RefCell::new(None),
    })
}

pub fn main(_args: &[String]) -> i32 {
    let ctx = match context() {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    match ctx.run() {
        Ok(()) => 0,
        Err(Fail::Caught(e)) => {
            eprintln!(
                "ci-main-red: {e}. The run's log says which call failed; re-run the job once GitHub answers."
            );
            1
        }
        Err(Fail::Crash(e)) => {
            eprintln!("ci-main-red: {e}");
            1
        }
    }
}
