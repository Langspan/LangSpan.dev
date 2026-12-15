use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::child::{LOG_BYTES, OUT_BYTES, TIMEOUT_S, gh, run_capped};
use super::{Ctx, Fail, field, get, list, prefix, pystr, text};

const RUNS_LOOKED_AT: usize = 20;
const COMMITS_LISTED: usize = 50;
const TESTS_LISTED: usize = 50;
const LOG_JOBS: usize = 3;
const LOG_LINES: usize = 15;
const LINE_CHARS: usize = 300;

static TIMESTAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\d{4}-\d\d-\d\dT[\d:.]+Z ").expect("TIMESTAMP"));
static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)").expect("ANSI")
});
static UNPRINTABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[[\p{Cc}\p{Cf}\p{Co}\p{Cn}\p{Zl}\p{Zp}\p{Zs}]--\x20]").expect("UNPRINTABLE")
});
static TILDES: LazyLock<Regex> = LazyLock::new(|| Regex::new("~{3,}").expect("TILDES"));
static ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"##\[error\]|\Aerror(\[|:)|\A(FAIL|TIMEOUT|SIGSEGV|SIGABRT|SIGKILL) \[|panicked at")
        .expect("ERROR")
});
static INFRA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\A##\[error\].*(Failed to CreateArtifact|ETIMEDOUT|ECONNRESET|",
        r"Failed to (restore|save) cache|Cache service responded with 5\d\d|",
        r"runner has received a shutdown signal|lost communication with the server)"
    ))
    .expect("INFRA")
});
static PR_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(#(\d+)\)\s*\z").expect("PR_NUMBER"));

const REVERT_TAIL: &str = concat!(
    "Nothing is reverted automatically. While this issue has the `main-red` label, `langspan land` refuses every ",
    "landing on main but an exact `git revert` of the breaking commit with a `Fixes-main-red: #N` ",
    "line naming this issue."
);

pub fn inline(text: &str) -> String {
    prefix(
        &crate::py::words(text).join(" ").replace('`', ""),
        LINE_CHARS,
    )
}

fn log_line(raw: &str) -> String {
    let line = TIMESTAMP.replace(raw, "");
    let line = ANSI.replace_all(&line, "");
    let line = UNPRINTABLE.replace_all(crate::py::strip(&line), "");
    prefix(&TILDES.replace_all(&line, "~~"), LINE_CHARS)
}

fn key(id: &Value) -> String {
    id.to_string()
}

type Infra = Option<(Value, String)>;
type Logs = Vec<(String, Vec<String>)>;

fn lines_of<'a>(logs: &'a Logs, id: &Value) -> Option<&'a Vec<String>> {
    let id = key(id);
    logs.iter().find(|(k, _)| *k == id).map(|(_, v)| v)
}

impl Ctx {
    fn escape_flag(&self) -> Result<Vec<String>, Fail> {
        if let Some(flag) = self.escape.borrow().as_ref() {
            return Ok(flag.clone());
        }
        let cmd = ["gh", "api", "--help"].map(String::from);
        let ran = run_capped(&cmd, OUT_BYTES, TIMEOUT_S, None, None)?;
        if ran.code != 0 {
            return Err(Fail::Caught(format!(
                "gh api --help exited {}: {}",
                ran.code, ran.first
            )));
        }
        let wanted = b"--allow-escape-sequences";
        let flag = if ran.out.windows(wanted.len()).any(|w| w == wanted) {
            vec!["--allow-escape-sequences".to_string()]
        } else {
            Vec::new()
        };
        *self.escape.borrow_mut() = Some(flag.clone());
        Ok(flag)
    }

    fn read_log(&self, job_id: &Value) -> Result<String, Fail> {
        let mut cmd = vec![
            "gh".to_string(),
            "api".to_string(),
            format!("repos/{}/actions/jobs/{}/logs", self.repo, pystr(job_id)),
        ];
        cmd.extend(self.escape_flag()?);
        let ran = run_capped(&cmd, LOG_BYTES, TIMEOUT_S * 2, None, None)?;
        if ran.code != 0 && !ran.full {
            return Err(Fail::Caught(ran.first));
        }
        Ok(String::from_utf8_lossy(&ran.out).into_owned())
    }

    fn platform_job(&self, name: &str) -> bool {
        name == self.platform || name.starts_with(&format!("{} ", self.platform))
    }

    fn failing_jobs(&self, jobs: &[Value]) -> Result<Vec<Value>, Fail> {
        let mut bad = Vec::new();
        for job in jobs {
            let name = match get(job, "name")? {
                None => "",
                Some(name) => text(name)?,
            };
            let conclusion = get(job, "conclusion")?.and_then(Value::as_str);
            if self.platform_job(name)
                && matches!(conclusion, Some("failure" | "cancelled" | "timed_out"))
            {
                bad.push(job.clone());
            }
        }
        let mut keyed = Vec::new();
        for job in bad {
            let last = field(&job, "name")?.as_str() == Some(self.platform.as_str());
            keyed.push((last, job));
        }
        keyed.sort_by_key(|(last, _)| *last);
        Ok(keyed.into_iter().map(|(_, job)| job).collect())
    }

    fn read_logs(&self, jobs: &[Value]) -> Result<(Logs, Vec<String>), Fail> {
        let (mut logs, mut notes) = (Vec::new(), Vec::new());
        for job in jobs.iter().take(LOG_JOBS) {
            let id = field(job, "id")?;
            let text = match self.read_log(id) {
                Ok(text) => text,
                Err(Fail::Caught(e)) => {
                    notes.push(format!(
                        "Could not read the log of {}: {}",
                        inline(&pystr(field(job, "name")?)),
                        inline(&e)
                    ));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let lines = crate::py::splitlines(&text)
                .into_iter()
                .map(log_line)
                .filter(|line| ERROR.is_match(line))
                .collect();
            let id = key(id);
            match logs.iter_mut().find(|(k, _)| *k == id) {
                Some(slot) => slot.1 = lines,
                None => logs.push((id, lines)),
            }
        }
        Ok((logs, notes))
    }

    fn failed_test_names(&self, run_id: &str) -> Result<(Option<Vec<String>>, String), Fail> {
        let dest = temporary_dir().map_err(Fail::Crash)?;
        let found = self.failed_tests_in(run_id, &dest);
        let _ = std::fs::remove_dir_all(&dest);
        found
    }

    fn failed_tests_in(
        &self,
        run_id: &str,
        dest: &Path,
    ) -> Result<(Option<Vec<String>>, String), Fail> {
        let pattern = format!("junit-{}-*", self.platform.to_lowercase());
        let dir = dest.to_string_lossy().into_owned();
        match gh(
            &[
                "run",
                "download",
                run_id,
                "--repo",
                &self.repo,
                "--pattern",
                &pattern,
                "--dir",
                &dir,
            ],
            None,
        ) {
            Ok(_) => {}
            Err(Fail::Caught(e)) => {
                if !e.contains("no valid artifacts") {
                    return Ok((
                        None,
                        format!("Could not download the JUnit reports: {}", inline(&e)),
                    ));
                }
            }
            Err(e) => return Err(e),
        }
        let env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(k, _)| k != "GITHUB_OUTPUT")
            .collect();
        let script = self.scripts.join("ci-failed-tests.sh");
        let mut names = Vec::new();
        for (top, files) in walk(dest) {
            for name in files {
                if !name.ends_with(".xml") {
                    continue;
                }
                let cmd = [
                    "bash".to_string(),
                    script.to_string_lossy().into_owned(),
                    top.join(&name).to_string_lossy().into_owned(),
                ];
                match run_capped(&cmd, OUT_BYTES, TIMEOUT_S, None, Some(env.clone())) {
                    Ok(ran) => names.extend(
                        crate::py::splitlines(&String::from_utf8_lossy(&ran.out))
                            .into_iter()
                            .filter(|n| !n.is_empty())
                            .map(str::to_string),
                    ),
                    Err(Fail::Caught(e)) => {
                        return Ok((
                            None,
                            format!(
                                "Could not read the JUnit report {}: {}",
                                inline(&name),
                                inline(&e)
                            ),
                        ));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok((Some(names), String::new()))
    }

    fn last_green(&self, run: &Value) -> Result<Option<Value>, Fail> {
        let event = if self.workflow == "check.yml" {
            "&event=push"
        } else {
            ""
        };
        let created = field(run, "created_at")?;
        let runs = self.api(&format!(
            "repos/{}/actions/workflows/{}/runs?branch=main{event}&status=completed&per_page={RUNS_LOOKED_AT}&created=%3C{}",
            self.repo,
            self.workflow,
            pystr(created)
        ))?;
        let empty = Value::Array(Vec::new());
        let earlier_runs = get(&runs, "workflow_runs")?.unwrap_or(&empty);
        for earlier in list(earlier_runs)? {
            if field(earlier, "id")? == field(run, "id")? {
                continue;
            }
            let (Some(at), Some(this)) = (field(earlier, "created_at")?.as_str(), created.as_str())
            else {
                return Err(Fail::Crash("TypeError: created_at is not a string".into()));
            };
            if at >= this {
                continue;
            }
            let jobs = self.api(&format!(
                "repos/{}/actions/runs/{}/jobs?per_page=100",
                self.repo,
                pystr(field(earlier, "id")?)
            ))?;
            for job in list(field(&jobs, "jobs")?)? {
                if field(job, "name")?.as_str() == Some(self.platform.as_str())
                    && field(job, "conclusion")?.as_str() == Some("success")
                {
                    return Ok(Some(earlier.clone()));
                }
            }
        }
        Ok(None)
    }

    fn merged_since(&self, run: &Value) -> Result<String, Fail> {
        let platform = &self.platform;
        let green = match self.last_green(run) {
            Ok(Some(green)) => green,
            Ok(None) => {
                return Ok(format!(
                    "No green {platform} run on main among the last {RUNS_LOOKED_AT}, so the commits since are not listed."
                ));
            }
            Err(Fail::Caught(e)) => {
                return Ok(format!(
                    "Could not find the last green {platform} run: {}",
                    inline(&e)
                ));
            }
            Err(e) => return Err(e),
        };
        let head_sha = text(field(&green, "head_sha")?)?;
        let head = format!(
            "Since the last green {platform} run on main, [run {}]({}) at `{}`:",
            pystr(field(&green, "id")?),
            pystr(field(&green, "html_url")?),
            prefix(head_sha, 7)
        );
        let compared = self
            .api(&format!(
                "repos/{}/compare/{head_sha}...{}",
                self.repo,
                self.tested(run)?
            ))
            .and_then(|v| field(&v, "commits").cloned());
        let commits = match compared {
            Ok(commits) => commits,
            Err(Fail::Caught(e)) => {
                return Ok(format!(
                    "{head} could not compare the commits: {}",
                    inline(&e)
                ));
            }
            Err(e) => return Err(e),
        };
        let commits = list(&commits)?;
        let mut rows = Vec::new();
        for c in &commits[commits.len().saturating_sub(COMMITS_LISTED)..] {
            let message = text(field(field(c, "commit")?, "message")?)?;
            let subject = crate::py::splitlines(message)
                .first()
                .copied()
                .unwrap_or("")
                .to_string();
            let reference = match PR_NUMBER.captures(&subject) {
                Some(found) => format!("#{}", &found[1]),
                None => format!("`{}`", prefix(text(field(c, "sha")?)?, 7)),
            };
            rows.push(format!("- {reference} `{}`", inline(&subject)));
        }
        if commits.len() > COMMITS_LISTED {
            rows.insert(
                0,
                format!("- and {} earlier commits", commits.len() - COMMITS_LISTED),
            );
        }
        let listed = if rows.is_empty() {
            "- no commit".to_string()
        } else {
            rows.join("\n")
        };
        Ok(format!("{head}\n\n{listed}"))
    }

    fn infrastructure(
        &self,
        jobs: &[Value],
        logs: &Logs,
        names: &Option<Vec<String>>,
    ) -> Result<Infra, Fail> {
        if !matches!(names, Some(n) if n.is_empty()) {
            return Ok(None);
        }
        let mut shards = Vec::new();
        for job in jobs {
            if field(job, "name")?.as_str() != Some(self.platform.as_str()) {
                shards.push(job);
            }
        }
        let Some(first) = shards.first() else {
            return Ok(None);
        };
        for job in &shards {
            match lines_of(logs, field(job, "id")?) {
                Some(lines) if !lines.is_empty() && lines.iter().all(|l| INFRA.is_match(l)) => {}
                _ => return Ok(None),
            }
        }
        let line = lines_of(logs, field(first, "id")?)
            .and_then(|lines| lines.first())
            .cloned()
            .unwrap_or_default();
        Ok(Some(((*first).clone(), line)))
    }

    fn job_report(
        &self,
        run: &Value,
        names: &Option<Vec<String>>,
    ) -> Result<(String, String, Infra), Fail> {
        let all = self.api(&format!(
            "repos/{}/actions/runs/{}/jobs?per_page=100",
            self.repo,
            pystr(field(run, "id")?)
        ))?;
        let jobs = self.failing_jobs(list(field(&all, "jobs")?)?)?;
        let mut rows = Vec::new();
        for j in &jobs {
            rows.push(format!(
                "- [{}]({}): {}",
                inline(&pystr(field(j, "name")?)),
                pystr(field(j, "html_url")?),
                pystr(field(j, "conclusion")?)
            ));
        }
        let job_list = if rows.is_empty() {
            "No failing job was listed.".to_string()
        } else {
            rows.join("\n")
        };
        let (logs, notes) = self.read_logs(&jobs)?;
        let errors = error_lines(&jobs, &logs, notes)?;
        let infra = self.infrastructure(&jobs, &logs, names)?;
        Ok((job_list, errors, infra))
    }
}

fn error_lines(jobs: &[Value], logs: &Logs, notes: Vec<String>) -> Result<String, Fail> {
    let (mut shown, mut more, mut count) = (Vec::new(), false, 0);
    for job in jobs {
        let mut header = false;
        let Some(lines) = lines_of(logs, field(job, "id")?) else {
            continue;
        };
        for line in lines {
            if count == LOG_LINES {
                more = true;
                break;
            }
            if !header {
                shown.push(format!("--- {}", inline(&pystr(field(job, "name")?))));
                header = true;
            }
            shown.push(line.clone());
            count += 1;
        }
    }
    let mut parts = Vec::new();
    if shown.is_empty() {
        parts.push("No error line was found in the logs.".to_string());
    } else {
        parts.push(format!(
            "Log text from the jobs, quoted as data:\n\n~~~~text\n{}\n~~~~",
            shown.join("\n")
        ));
    }
    if more {
        parts.push("More error lines are in the job logs.".to_string());
    }
    parts.extend(notes);
    Ok(parts.join("\n\n"))
}

fn failed_tests(names: &Option<Vec<String>>, note: &str) -> String {
    let Some(names) = names else {
        return note.to_string();
    };
    if names.is_empty() {
        return "No failed test was recorded: the job failed outside the tests, or stopped before their report. The failing jobs' logs say where.".to_string();
    }
    let mut listed = names
        .iter()
        .take(TESTS_LISTED)
        .map(|n| format!("- `{}`", inline(n)))
        .collect::<Vec<_>>()
        .join("\n");
    if names.len() > TESTS_LISTED {
        listed.push_str(&format!(
            "\n- and {} more; the JUnit reports list them all",
            names.len() - TESTS_LISTED
        ));
    }
    listed
}

fn temporary_dir() -> Result<PathBuf, String> {
    let base = std::env::temp_dir();
    for _ in 0..100 {
        let token = super::super::flaky_tests::token_hex()?;
        let dir = base.join(format!("tmp{}", &token[..8]));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(crate::py::os_error(&e, &dir)),
        }
    }
    Err("No usable temporary directory name found".into())
}

fn walk(top: &Path) -> Vec<(PathBuf, Vec<String>)> {
    let mut found = Vec::new();
    let mut pending = vec![top.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
            let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
            if is_dir {
                if !is_link {
                    pending.push(path);
                }
            } else {
                files.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        files.sort();
        found.push((dir, files));
    }
    found.sort_by(|a, b| a.0.to_string_lossy().cmp(&b.0.to_string_lossy()));
    found
}

pub fn attempt(run: &Value) -> Result<i64, Fail> {
    let invalid = |v: &str| {
        Fail::Caught(format!(
            "invalid literal for int() with base 10: {}",
            crate::py::repr(v)
        ))
    };
    match get(run, "run_attempt")? {
        None | Some(Value::Null) | Some(Value::Bool(_)) => Ok(1),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(0) => Ok(1),
            Some(n) => Ok(n),
            None => Ok(n
                .as_f64()
                .map_or(1, |f| if f == 0.0 { 1 } else { f.trunc() as i64 })),
        },
        Some(Value::String(s)) if s.is_empty() => Ok(1),
        Some(Value::String(s)) => crate::py::strip(s).parse().map_err(|_| invalid(s)),
        Some(other) => Err(Fail::Crash(format!(
            "TypeError: int() argument must be a string or a number, not {}",
            super::type_name(other)
        ))),
    }
}

pub fn red_report(ctx: &Ctx, run: &Value) -> Result<(String, Infra), Fail> {
    let sha = ctx.tested(run)?;
    let commit = format!(
        "[`{}`]({}/{}/commit/{sha})",
        prefix(&sha, 7),
        ctx.server_url,
        ctx.repo
    );
    let (names, note) = ctx.failed_test_names(&pystr(field(run, "id")?))?;
    let (job_list, errors, infra) = match ctx.job_report(run, &names) {
        Ok(found) => found,
        Err(Fail::Caught(e)) => (
            format!("Could not list the jobs: {}", inline(&e)),
            "No log was read.".to_string(),
            None,
        ),
        Err(e) => return Err(e),
    };
    let mut run_line = format!("Run: {}", pystr(field(run, "html_url")?));
    let tries = attempt(run)?;
    if tries > 1 {
        run_line.push_str(&format!(" (attempt {tries}: its failed jobs were rerun)"));
    }
    let platform = &ctx.platform;
    let mut sections = vec![
        format!(
            "The {platform} checks ended with {} on main at {commit}.\n\n{run_line}",
            ctx.result
        ),
        format!("### Failing jobs\n\n{job_list}"),
        format!("### Failed tests\n\n{}", failed_tests(&names, &note)),
        format!("### First error lines\n\n{errors}"),
        format!(
            "### Merged since the last green run\n\n{}",
            ctx.merged_since(run)?
        ),
    ];
    let tail = if platform == "macOS" {
        format!(
            "macOS runs after merge (macos-postmerge.yml), so no landing gate ran it. {REVERT_TAIL}"
        )
    } else {
        REVERT_TAIL.to_string()
    };
    sections.push(format!(
        "{tail} When {platform} is green again, landing resumes. Closing the incident requires a {} line.", super::FORMAT

    ));
    Ok((format!("{}\n", sections.join("\n\n")), infra))
}
