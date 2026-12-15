mod bodies;
mod shell;

use super::cla::pyval::{self, Outcome, get, str_of};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const DEADLINE_S: f64 = 20.0;

enum Stop {
    Deny(String),
    Crash(String),
}

type Res<T> = Result<T, Stop>;

fn deny<T>(reason: impl Into<String>) -> Res<T> {
    Err(Stop::Deny(reason.into()))
}

fn gh_word(text: &str) -> bool {
    crate::re!(r"(?i)\bgh\b").is_match(text)
}

fn may_close(text: &str) -> bool {
    let text = text.replace("\\\n", "");
    gh_word(&text) && crate::re!(r"(?i)close|\bapi\b").is_match(&text)
}

fn may_publish(text: &str) -> bool {
    let text = text.replace("\\\n", "");
    gh_word(&text)
        && crate::re!(
            r"(?i)close|\bapi\b|\bcomment\b|\breview\b|\bcreate\b|\bedit\b|body-file|--body"
        )
        .is_match(&text)
}

struct Close {
    repo: Option<String>,
    reason: String,
    comment: String,
    issue: Option<String>,
}

type Values = BTreeMap<&'static str, Vec<shell::Word>>;

fn close_flag(name: &str) -> Option<Option<&'static str>> {
    Some(match name {
        "-R" | "--repo" => Some("repo"),
        "-r" | "--reason" => Some("reason"),
        "-c" | "--comment" => Some("comment"),
        "--duplicate-of" => None,
        _ => return None,
    })
}

fn api_flag(name: &str) -> Option<Option<&'static str>> {
    Some(match name {
        "-X" | "--method" => Some("method"),
        "-f" | "-F" | "--field" | "--raw-field" => Some("field"),
        "--input" => Some("input"),
        "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview"
        | "--hostname" | "--cache" => None,
        _ => return None,
    })
}

fn any_flag(name: &str) -> Option<Option<&'static str>> {
    close_flag(name).or_else(|| api_flag(name))
}

fn kept(word: &shell::Word, text: &str) -> shell::Word {
    shell::Word {
        text: text.to_string(),
        substitutes: word.substitutes,
    }
}

fn options(
    args: &[shell::Word],
    table: fn(&str) -> Option<Option<&'static str>>,
) -> (Values, Vec<shell::Word>) {
    let mut values = Values::new();
    let mut words = Vec::new();
    let mut args = args.iter();
    while let Some(word) = args.next() {
        let (name, eq, value) = match word.split_once('=') {
            Some((n, v)) => (n, true, v),
            None => (word.as_str(), false, ""),
        };
        let two: String = word.chars().take(2).collect();
        let (key, value) = if name.starts_with("--") && eq && table(name).is_some() {
            (table(name), kept(word, value))
        } else if table(word).is_some() {
            (table(word), args.next().cloned().unwrap_or_default())
        } else if table(&two).is_some() && !word.starts_with("--") && word.chars().count() > 2 {
            let rest = &word.text[two.len()..];
            (
                table(&two),
                kept(word, rest.strip_prefix('=').unwrap_or(rest)),
            )
        } else {
            if !word.starts_with('-') {
                words.push(word.clone());
            }
            continue;
        };
        if let Some(Some(key)) = key {
            values.entry(key).or_default().push(value);
        }
    }
    (values, words)
}

fn is_gh(word: &shell::Word) -> bool {
    let name = word.rsplit('/').next().unwrap_or(word);
    name.eq_ignore_ascii_case("gh") || name.eq_ignore_ascii_case("agent-gh")
}

fn closes(command: &str) -> Result<Vec<Close>, String> {
    let mut found = Vec::new();
    for segment in shell::segments(command)? {
        let Some(at) = segment.iter().position(is_gh) else {
            continue;
        };
        let env_repo = segment[..at]
            .iter()
            .find_map(|w| w.strip_prefix("GH_REPO="))
            .map(str::to_string);
        let (values, words) = options(&segment[at + 1..], any_flag);
        let close = if words.len() >= 2 && words[0] == "issue" && words[1] == "close" {
            Some(close_args(&segment[at + 1..], &values))
        } else if words.first().is_some_and(|w| w == "api") {
            api_close(&values, &words[1..])
        } else {
            continue;
        };
        if let Some(mut close) = close {
            let from_env = std::env::var("GH_REPO").ok();
            close.repo = [close.repo.take(), env_repo, from_env]
                .into_iter()
                .flatten()
                .find(|r| !r.is_empty());
            found.push(close);
        }
    }
    Ok(found)
}

fn last(values: &Values, key: &str) -> Option<String> {
    values
        .get(key)
        .and_then(|v| v.last().map(|w| w.text.clone()))
}

fn py_isdigit(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            c.is_ascii_digit()
                || "⁰¹²³⁴⁵⁶⁷⁸⁹₀₁₂₃₄₅₆₇₈₉".contains(c)
                || !c.is_ascii() && crate::re!(r"^\p{Nd}\z").is_match(c.encode_utf8(&mut [0; 4]))
        })
}

fn close_args(args: &[shell::Word], global: &Values) -> Close {
    let (values, words) = options(args, close_flag);
    let issue = words.get(2).map(|w| w.text.clone()).unwrap_or_default();
    let url = crate::re!(r"^https?://[^/]+/([^/]+/[^/]+)/issues/(\d+)").captures(&issue);
    let repo = values
        .get("repo")
        .filter(|v| !v.is_empty())
        .or_else(|| global.get("repo").filter(|v| !v.is_empty()))
        .and_then(|v| v.last().map(|w| w.text.clone()));
    let bare = issue.trim_start_matches('#');
    let number = match &url {
        Some(found) => found.get(2).map(|m| m.as_str().to_string()),
        None if py_isdigit(bare) => Some(bare.to_string()),
        None => None,
    };
    let url_repo = url
        .as_ref()
        .and_then(|found| found.get(1).map(|m| m.as_str().to_string()));
    Close {
        repo: repo.filter(|r| !r.is_empty()).or(url_repo),
        reason: last(&values, "reason").unwrap_or_default(),
        comment: values
            .get("comment")
            .map(|v| {
                v.iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default(),
        issue: number,
    }
}

fn api_close(values: &Values, words: &[shell::Word]) -> Option<Close> {
    let listed = values.get("field").cloned().unwrap_or_default();
    let mut fields: Vec<(String, String)> = Vec::new();
    for f in &listed {
        let (k, v) = f.split_once('=').unwrap_or((f.as_str(), ""));
        match fields.iter_mut().find(|(known, _)| known == k) {
            Some(slot) => slot.1 = v.to_string(),
            None => fields.push((k.to_string(), v.to_string())),
        }
    }
    let field = |key: &str| {
        fields
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    };
    let text = listed
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let graphql = words.first().is_some_and(|w| w == "graphql");
    let query = field("query");
    let unread: Vec<&str> = fields
        .iter()
        .map(|(_, v)| v.as_str())
        .filter(|v| v.starts_with('@') || v.contains("$(") || v.contains('`'))
        .collect();
    let has_input = values.get("input").is_some_and(|v| !v.is_empty());
    let graphql_close = crate::re!(r"(?i)closeIssue|updateIssue(?:.|\n)*\bstate\s*:\s*CLOSED");
    if graphql_close.is_match(&text)
        || graphql
            && (has_input
                || unread.contains(&query)
                || query.to_lowercase().contains("mutation")
                    && (!unread.is_empty()
                        || fields
                            .iter()
                            .any(|(_, v)| crate::py::strip(v).to_uppercase() == "CLOSED")))
    {
        let reason = if text.to_uppercase().contains("NOT_PLANNED") {
            "not planned"
        } else {
            ""
        };
        return Some(Close {
            repo: None,
            reason: reason.into(),
            comment: String::new(),
            issue: None,
        });
    }
    let path = words.first().and_then(|w| {
        crate::re!(r"^(?:https?://[^/]+)?/?repos/([^/]+)/([^/]+)/issues/(\d+)/?\n?\z").captures(w)
    })?;
    let method = last(values, "method")
        .unwrap_or_else(|| "POST".into())
        .to_uppercase();
    let closed = crate::py::strip(field("state")).to_lowercase() == "closed";
    if method == "GET" || !(closed || has_input) {
        return None;
    }
    let group = |i| path.get(i).map_or("", |m| m.as_str());
    let (owner, name, number) = (group(1), group(2), group(3));
    let joined = format!("{owner}{name}");
    let repo = (!joined.contains('{') && !joined.contains(':')).then(|| format!("{owner}/{name}"));
    Some(Close {
        repo,
        reason: field("state_reason").to_string(),
        comment: String::new(),
        issue: Some(number.to_string()),
    })
}

struct Guard {
    cwd: Value,
    deadline: Instant,
}

struct Ran {
    status: i32,
    stdout: String,
    stderr: String,
}

fn error_class(e: &std::io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(libc::ENOENT) => "FileNotFoundError",
        Some(libc::ENOTDIR) => "NotADirectoryError",
        Some(libc::EACCES | libc::EPERM) => "PermissionError",
        Some(libc::EISDIR) => "IsADirectoryError",
        _ => "OSError",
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

fn decode(bytes: &str) -> String {
    crate::py::universal_newlines(bytes.to_string())
}

impl Guard {
    fn remaining(&self) -> Res<Duration> {
        match self.deadline.checked_duration_since(Instant::now()) {
            Some(left) if !left.is_zero() => Ok(left),
            _ => deny("main CI couldn't be checked in time; try again."),
        }
    }

    fn run(&self, argv: &[String]) -> Res<Ran> {
        self.remaining()?;
        let Value::String(cwd) = &self.cwd else {
            return Err(Stop::Crash(format!(
                "TypeError: expected str, bytes or os.PathLike object, not {}",
                type_name(&self.cwd)
            )));
        };
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]).current_dir(cwd);
        let started = std::time::Instant::now();
        let budget = self
            .deadline
            .checked_duration_since(started)
            .unwrap_or_default();
        let spawned = pyval::run_with_timeout(command, budget, true);
        let (outcome, _) = match spawned {
            Ok(found) => found,
            Err(e) => {
                let name = if Path::new(cwd).is_dir() {
                    argv[0].clone()
                } else {
                    cwd.clone()
                };
                return Err(Stop::Crash(format!(
                    "{}: {}",
                    error_class(&e),
                    crate::py::os_error(&e, Path::new(&name))
                )));
            }
        };
        match outcome {
            Outcome::Done(ran) => Ok(Ran {
                status: ran.status,
                stdout: decode(&ran.stdout),
                stderr: decode(&ran.stderr),
            }),
            Outcome::TimedOut if budget.is_zero() => {
                deny("main CI couldn't be checked in time; try again.")
            }
            Outcome::TimedOut => deny(format!(
                "`{}` didn't answer in time; main CI is unknown. Try again.",
                argv[1..argv.len().min(3)].join(" ")
            )),
        }
    }

    fn git(&self, args: &[&str]) -> Res<Option<String>> {
        let mut argv = vec!["git".to_string()];
        argv.extend(args.iter().map(|a| (*a).to_string()));
        let ran = self.run(&argv)?;
        Ok((ran.status == 0).then(|| crate::py::strip(&ran.stdout).to_string()))
    }

    fn landing_commit(&self, comment: &str) -> Res<(String, String)> {
        let sha = crate::re!(r"\b[0-9a-fA-F]{7,40}\b");
        for word in crate::py::finds(sha, comment, 0) {
            let Some(word) = word.get(0) else { continue };
            let spec = format!("{}^{{commit}}", word.as_str());
            let full = self.git(&["rev-parse", "--verify", "--quiet", &spec])?;
            let Some(full) = full.filter(|f| !f.is_empty()) else {
                continue;
            };
            if self
                .git(&["merge-base", "--is-ancestor", &full, "origin/main"])?
                .is_some()
            {
                let label = format!("{} (named in the comment)", pyval::chars_prefix(&full, 12));
                return Ok((full, label));
            }
        }
        let head = self.git(&["rev-parse", "--verify", "--quiet", "origin/main^{commit}"])?;
        match head.filter(|h| !h.is_empty()) {
            Some(head) => {
                let label = format!("origin/main head {}", pyval::chars_prefix(&head, 12));
                Ok((head, label))
            }
            None => deny(
                "origin/main is unknown in this checkout; run `git fetch origin` and try again.",
            ),
        }
    }

    fn check_green(&self, gh: &str, repo: Option<&str>, commit: &str, label: &str) -> Res<()> {
        let mut argv: Vec<String> = [
            gh,
            "run",
            "list",
            "--branch",
            "main",
            "--commit",
            commit,
            "--limit",
            "100",
            "--json",
            "status,conclusion,name",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        if let Some(repo) = repo {
            argv.extend(["-R".to_string(), repo.to_string()]);
        }
        let ran = self.run(&argv)?;
        if ran.status != 0 {
            return deny(format!(
                "`gh run list` failed ({}); main CI for {label} is unknown. Run `gh auth status` and try again.",
                last_line(&ran)
            ));
        }
        let runs = match serde_json::from_str::<Value>(&ran.stdout) {
            Ok(Value::Array(runs)) if runs.iter().all(Value::is_object) => runs,
            _ => {
                return deny(format!(
                    "`gh run list` printed no list of runs; main CI for {label} is unknown."
                ));
            }
        };
        if runs.is_empty() {
            return deny(format!(
                "main has no workflow runs for {label} yet. Wait for CI, or name a pushed main head in --comment."
            ));
        }
        let name = |r: &Value| r.get("name").map_or_else(|| "?".to_string(), str_of);
        let mut going: Vec<String> = runs
            .iter()
            .filter(|r| get(r, "status") != "completed")
            .map(name)
            .collect();
        going.sort();
        if !going.is_empty() {
            return deny(format!(
                "main CI for {label} is still running ({}). Close the issue after it finishes green.",
                going.join(", ")
            ));
        }
        let mut red: Vec<String> = runs
            .iter()
            .filter(|r| get(r, "conclusion") != "success")
            .map(|r| {
                let conclusion = get(r, "conclusion");
                let shown = if pyval::truthy(conclusion) {
                    str_of(conclusion)
                } else {
                    "none".into()
                };
                format!("{}: {shown}", name(r))
            })
            .collect();
        red.sort();
        if !red.is_empty() {
            return deny(format!(
                "main CI for {label} is not green ({}). Leave the issue open until main CI passes, or close it with --reason \"not planned\" if it isn't fixed.",
                red.join("; ")
            ));
        }
        Ok(())
    }

    fn main_red(&self, gh: &str, close: &Close) -> Res<bool> {
        let Some(issue) = &close.issue else {
            return Ok(true);
        };
        let mut argv: Vec<String> = [gh, "issue", "view", issue, "--json", "labels"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if let Some(repo) = &close.repo {
            argv.extend(["-R".to_string(), repo.clone()]);
        }
        let ran = self.run(&argv)?;
        if ran.status != 0 {
            return deny(format!(
                "`gh issue view` failed ({}), so whether #{issue} is labeled main-red is unknown. Run `gh auth status` and try again.",
                last_line(&ran)
            ));
        }
        match labels(&ran.stdout) {
            Some(names) => Ok(names.contains("main-red")),
            None => deny(format!("`gh issue view` printed no labels for #{issue}.")),
        }
    }
}

fn labels(out: &str) -> Option<HashSet<String>> {
    let parsed: Value = serde_json::from_str(out).ok()?;
    let Value::Object(map) = &parsed else {
        return None;
    };
    match map.get("labels")? {
        Value::Array(items) => items
            .iter()
            .map(|label| match label {
                Value::Object(fields) => fields.get("name").map(str_of),
                _ => None,
            })
            .collect(),
        Value::Object(fields) if fields.is_empty() => Some(HashSet::new()),
        Value::String(s) if s.is_empty() => Some(HashSet::new()),
        _ => None,
    }
}

fn last_line(ran: &Ran) -> String {
    crate::py::splitlines(crate::py::strip(&ran.stderr))
        .last()
        .map_or_else(|| format!("exit {}", ran.status), |l| (*l).to_string())
}

fn executable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    path.exists() && !path.is_dir() && unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0
}

fn gh_path() -> Res<String> {
    let search = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    let mut seen = HashSet::new();
    for dir in search.split(':') {
        if !seen.insert(dir) {
            continue;
        }
        let candidate = Path::new(dir).join("gh");
        if executable(&candidate) {
            return Ok(candidate.to_string_lossy().into_owned());
        }
    }
    for path in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"] {
        if executable(Path::new(path)) {
            return Ok(path.into());
        }
    }
    deny("`gh` is not installed or not on PATH, so main CI can't be checked.")
}

fn py_float(text: &str) -> Option<f64> {
    let text = crate::py::strip(text);
    let bytes = text.as_bytes();
    let joined = bytes.iter().enumerate().all(|(i, b)| {
        *b != b'_'
            || i > 0
                && bytes[i - 1].is_ascii_digit()
                && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
    });
    if !joined {
        return None;
    }
    text.replace('_', "").parse::<f64>().ok()
}

fn deadline_seconds() -> Res<f64> {
    let Ok(raw) = std::env::var("ISSUE_CLOSE_GUARD_DEADLINE_S") else {
        return Ok(DEADLINE_S);
    };
    match py_float(&raw) {
        Some(seconds) if seconds < DEADLINE_S => Ok(seconds),
        Some(_) => Ok(DEADLINE_S),
        None => Err(Stop::Crash(format!(
            "ValueError: could not convert string to float: {}",
            crate::py::repr(&raw)
        ))),
    }
}

fn event_command(raw: &str) -> Option<(Value, Value)> {
    let event: Value = serde_json::from_str(raw).ok()?;
    let input = event.as_object()?.get("tool_input")?;
    let command = input.as_object()?.get("command")?.clone();
    let cwd = get(&event, "cwd").clone();
    Some((command, cwd))
}

fn guard(raw: &str) -> Res<()> {
    let Some((command, cwd)) = event_command(raw) else {
        if may_close(raw) {
            return deny("the hook input is unreadable and may close an issue.");
        }
        if may_publish(raw) {
            return deny("the hook input is unreadable and may publish a body.");
        }
        return Ok(());
    };
    let cwd = if pyval::truthy(&cwd) {
        cwd
    } else {
        match std::env::current_dir() {
            Ok(dir) => json!(dir.to_string_lossy()),
            Err(e) => {
                return Err(Stop::Crash(format!(
                    "{}: {}",
                    error_class(&e),
                    crate::py::os_error(&e, Path::new("")).trim_end_matches(": ''")
                )));
            }
        }
    };
    let Value::String(command) = command else {
        return Ok(());
    };
    let joined = command.replace("\\\n", "");
    let stdin_bodies = shell::body_file_stdin(&joined);
    let command = shell::resolve_heredocs(&command);
    if !may_publish(&command) {
        return Ok(());
    }
    let seconds = deadline_seconds()?;
    let started = Instant::now();
    let deadline = if seconds > 0.0 {
        started + Duration::try_from_secs_f64(seconds).unwrap_or(Duration::ZERO)
    } else {
        started
    };
    let found = match closes(&command) {
        Ok(found) => found,
        Err(error) => {
            if !gh_word(&command) {
                return Ok(());
            }
            return deny(format!(
                "can't read the command ({error}); write the close as a plain command."
            ));
        }
    };
    let cwd_text = match &cwd {
        Value::String(text) => text.clone(),
        _ => ".".to_string(),
    };
    let published = match bodies::publication(&command, &stdin_bodies, Path::new(&cwd_text)) {
        Ok(published) => published,
        Err(error) => {
            return deny(format!(
                "can't read the command ({error}); write the close as a plain command."
            ));
        }
    };
    match bodies::content_hits(&published, Path::new(&cwd_text)) {
        Ok(hits) if hits.is_empty() => {}
        Ok(hits) => return deny(hits.join(" ")),
        Err(error) => {
            return deny(format!(
                "the content check could not read its blocklist ({error})."
            ));
        }
    }
    let guard = Guard { cwd, deadline };
    let mut checked: HashSet<(Option<String>, String)> = HashSet::new();
    for close in &found {
        let gh = gh_path()?;
        let mut red_issue = false;
        if crate::py::strip(&close.reason)
            .to_lowercase()
            .replace('_', " ")
            == "not planned"
        {
            red_issue = guard.main_red(&gh, close)?;
            if !red_issue {
                continue;
            }
        }
        let (commit, label) = guard.landing_commit(&close.comment)?;
        let key = (close.repo.clone(), commit);
        if checked.contains(&key) {
            continue;
        }
        match guard.check_green(&gh, close.repo.as_deref(), &key.1, &label) {
            Err(Stop::Deny(reason)) if red_issue => {
                let which = match &close.issue {
                    Some(issue) if !issue.is_empty() => format!("#{issue} is labeled main-red"),
                    _ => "this close names no issue number, so it may be the main-red issue".into(),
                };
                return deny(format!(
                    "{which}, and closing that for any reason needs green main CI: {reason}"
                ));
            }
            other => other?,
        }
        checked.insert(key);
    }
    if published.opaque {
        return deny(
            "can't read a body, title or comment this command would publish; pass it with --body or a readable --body-file.",
        );
    }
    Ok(())
}

fn print_deny(reason: &str) {
    let inner = pyval::dumps_pairs(&[
        ("hookEventName", json!("PreToolUse")),
        ("permissionDecision", json!("deny")),
        (
            "permissionDecisionReason",
            json!(format!("issue-close guard: {reason}")),
        ),
    ]);
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "{{\"hookSpecificOutput\": {inner}}}");
    let _ = out.flush();
}

pub fn main(_args: &[String]) -> i32 {
    let mut bytes = Vec::new();
    let read = std::io::stdin().read_to_end(&mut bytes);
    let outcome = match (read, String::from_utf8(bytes)) {
        (Err(e), _) => Err(Stop::Crash(format!("OSError: {e}"))),
        (Ok(_), Err(e)) => Err(Stop::Crash(format!(
            "UnicodeDecodeError: {}",
            crate::py::decode_error(e.as_bytes(), &e.utf8_error())
        ))),
        (Ok(_), Ok(text)) => guard(&crate::py::universal_newlines(text)),
    };
    match outcome {
        Ok(()) => {}
        Err(Stop::Deny(reason)) => print_deny(&reason),
        Err(Stop::Crash(error)) => print_deny(&format!(
            "the guard failed ({error}), so the close is denied."
        )),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(command: &str) -> Vec<(Option<String>, String, String, Option<String>)> {
        closes(command)
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.repo, c.reason, c.comment, c.issue))
            .collect()
    }

    #[test]
    fn issue_close_and_api_closes_are_read_with_their_repository_and_reason() {
        assert_eq!(
            found("gh issue close --repo=acme/w 12 -r 'not planned' -c a -c b"),
            [(
                Some("acme/w".into()),
                "not planned".into(),
                "a b".into(),
                Some("12".into())
            )]
        );
        assert_eq!(
            found("gh api -XPATCH repos/acme/w/issues/5 -Fstate=closed -f state_reason=x"),
            [(
                Some("acme/w".into()),
                "x".into(),
                String::new(),
                Some("5".into())
            )]
        );
        assert!(found("gh api -X GET repos/acme/w/issues/5 --input b.json").is_empty());
        assert!(found("gh pr close 3").is_empty());
    }

    #[test]
    fn only_text_naming_gh_and_a_close_or_the_api_may_close() {
        assert!(may_close("GH issue close 1"));
        assert!(may_close("g\\\nh api x"));
        assert!(!may_close("ghost close"));
        assert!(!may_close("gh issue view 1"));
    }

    #[test]
    fn a_bot_comment_with_a_session_link_is_refused_on_that_line() {
        let link = format!("https://{}/code/session_{}", "claude.ai", "0123");
        let command = format!("gh issue comment 9 --body 'ready\n{link}\n'");
        let raw =
            serde_json::json!({"tool_input": {"command": command}, "cwd": "/tmp"}).to_string();
        match guard(&raw) {
            Err(Stop::Deny(reason)) => {
                assert!(reason.contains("comment:2: agent session link"), "{reason}");
                assert!(!reason.contains(&link), "{reason}");
            }
            Err(Stop::Crash(error)) => panic!("crashed: {error}"),
            Ok(()) => panic!("the session link was published"),
        }
    }

    fn session_link() -> String {
        format!("https://{}/code/session_{}", "claude.ai", "0123")
    }

    fn decide(command: &str, cwd: &str) -> Result<(), String> {
        let raw = serde_json::json!({"tool_input": {"command": command}, "cwd": cwd}).to_string();
        match guard(&raw) {
            Ok(()) => Ok(()),
            Err(Stop::Deny(reason)) => Err(reason),
            Err(Stop::Crash(error)) => panic!("{command}: {error}"),
        }
    }

    fn assert_allowed(command: &str) {
        decide(command, "/tmp").unwrap_or_else(|reason| panic!("{command}: {reason}"));
    }

    fn assert_refused(command: &str, line: &str) {
        let link = session_link();
        let reason = decide(command, "/tmp").expect_err(command);
        assert!(reason.contains(line), "{command}\n{reason}");
        assert!(!reason.contains(&link), "{reason}");
    }

    #[test]
    fn every_supported_body_input_is_checked_and_a_clean_write_is_allowed() {
        let link = session_link();
        for command in [
            "gh issue comment 12 --body 'close soon'",
            "gh pr review 4 --body 'looks fine'",
            "gh pr create --title \"Close leaked fds\" --body 'It is fixed.'",
            "gh pr create --title \"Close leaked fds\" --body-file - <<'EOF'\nIt's fixed.\nEOF",
            "gh pr create --title \"Close stale sockets\" --body \"$(cat <<'EOF'\nAdds a \"grace period.\nEOF\n)\"",
            "gh issue view 12",
            "gh pr close 12",
            "gh pr checkout 3",
            "git status",
            "gh api -X=GET repos/acme/widgets/issues/5 --input body.json",
            "gh api graphql -f query='query($o:String!){ repository(owner:$o,name:\"r\"){ id } }' -f o=\"$(gh repo view --json owner -q .owner.login)\"",
        ] {
            assert_allowed(command);
        }

        let dir = std::env::temp_dir().join(format!("gh-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dirty = dir.join("dirty.txt");
        let clean = dir.join("clean.txt");
        let input = dir.join("body.json");
        std::fs::write(&input, json!({"body": format!("ok\n{link}\n")}).to_string()).unwrap();
        std::fs::write(&dirty, format!("ok\n{link}\n")).unwrap();
        std::fs::write(&clean, "ok\n").unwrap();
        let dirty = dirty.display().to_string();
        let clean = clean.display().to_string();
        assert_allowed(&format!("gh pr comment 3 --body-file '{clean}'"));
        assert_refused(
            &format!("gh pr edit 2 --body-file '{dirty}'"),
            "body:2: agent session link",
        );
        assert_refused(
            &format!("gh pr comment 3 -F '{dirty}'"),
            "comment:2: agent session link",
        );
        assert_refused(
            &format!("gh api --method POST --input '{}'", input.display()),
            "body:2: agent session link",
        );
        assert_refused(
            &format!("gh api -X POST repos/a/b/issues/1/comments -F body=@{dirty}"),
            "body:2: agent session link",
        );

        assert_refused(
            &format!("gh issue comment 9 --body 'ready\n{link}\n'"),
            "comment:2: agent session link",
        );
        assert_refused(
            &format!("gh issue comment 9 -b 'ready\n{link}'"),
            "comment:2: agent session link",
        );
        assert_refused(
            &format!("gh issue comment 9 --body='{link}'"),
            "comment:1: agent session link",
        );
        assert_refused(
            &format!("gh pr comment 3 --body '{link}'"),
            "comment:1: agent session link",
        );
        assert_refused(
            &format!("gh pr review 4 --body 'looks fine\n{link}'"),
            "review:2: agent session link",
        );
        assert_refused(
            &format!("gh pr review 4 -c -b 'looks fine\n{link}'"),
            "review:2: agent session link",
        );
        assert_refused(
            &format!("gh pr create --title t --body 'ok\n{link}'"),
            "body:2: agent session link",
        );
        assert_refused(
            &format!("gh issue create -t t -b '{link}'"),
            "body:1: agent session link",
        );
        assert_refused(
            &format!("gh issue edit 2 --body '{link}'"),
            "body:1: agent session link",
        );
        assert_refused(
            &format!("gh pr create -t 'ok\n{link}' -b ok"),
            "title:2: agent session link",
        );
        assert_refused(
            &format!("gh issue comment 9 --body-file - <<'EOF'\nok\n{link}\nEOF\n"),
            "comment:2: agent session link",
        );
        assert_refused(
            &format!("gh issue comment 9 --body \"$(cat <<'EOF'\nok\n{link}\nEOF\n)\""),
            "comment:2: agent session link",
        );
        assert_refused(
            &format!("gh issue close 9 --comment 'ok\n{link}'"),
            "comment:2: agent session link",
        );
        assert_refused(
            &format!("gh pr close 9 --comment '{link}'"),
            "comment:1: agent session link",
        );
        assert_refused(
            &format!("gh api -X POST repos/a/b/issues/9/comments -f body='ok\n{link}'"),
            "body:2: agent session link",
        );
        assert_refused(
            &format!(
                "gh api graphql -f query='mutation {{ addComment(input: {{body: \"{link}\"}}) {{ id }} }}'"
            ),
            "query:1: agent session link",
        );
        assert_refused(
            &format!("gh issue comment 5 --body 'ok'\ngh pr review 8 --body 'ok\n{link}'"),
            "review:2: agent session link",
        );

        let unread = decide("gh issue comment 1 --body \"$(cat notes.md)\"", "/tmp")
            .expect_err("unreadable body");
        assert!(unread.contains("can't read a body"), "{unread}");
        let editor = decide("gh issue create -t t --editor", "/tmp").expect_err("editor");
        assert!(editor.contains("can't read a body"), "{editor}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn magic_fields_graphql_variables_and_nested_bodies_are_checked() {
        let link = session_link();
        let dir = std::env::temp_dir().join(format!("gh-write-fields-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.to_str().unwrap();
        std::fs::write(dir.join("notes"), format!("ok\n{link}\n")).unwrap();
        std::fs::write(dir.join("clean"), "ok\n").unwrap();
        std::fs::write(
            dir.join("readq"),
            format!("query {{ viewer {{ login }} }}\n{link}\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("mutfile"),
            format!("mutation {{ addComment(input: {{body: \"x\"}}) {{ id }} }}\n{link}\n"),
        )
        .unwrap();

        let allow = |command: &str| {
            decide(command, cwd).unwrap_or_else(|reason| panic!("{command}: {reason}"));
        };
        let refuse = |command: &str, line: &str| {
            let reason = decide(command, cwd).expect_err(command);
            assert!(reason.contains(line), "{command}\n{reason}");
            assert!(!reason.contains(&link), "{reason}");
        };
        let quiet = |command: &str| {
            let found = bodies::publication(command, &[], Path::new(cwd))
                .unwrap_or_else(|error| panic!("{command}: {error}"));
            let hits = bodies::content_hits(&found, Path::new(cwd))
                .unwrap_or_else(|error| panic!("{command}: {error}"));
            assert!(!found.opaque, "{command}");
            assert!(hits.is_empty(), "{command}\n{hits:?}");
        };

        refuse(
            "gh api -X POST repos/a/b/issues/1/comments -F body=@notes",
            "body:2: agent session link",
        );
        refuse(
            "gh api -X POST repos/a/b/issues/1/comments -Fbody=@notes",
            "body:2: agent session link",
        );
        allow("gh api -X POST repos/a/b/issues/1/comments -F body=@clean");
        allow("gh api -X POST repos/a/b/issues/1/comments -f body=@notes");
        allow("gh api -X POST repos/a/b/issues/1/comments -f body=@-");
        allow("gh api -X POST repos/a/b/issues/1/comments -F body=@@notes");
        allow("gh api -X POST repos/a/b/issues/1/comments -f body=@missing");
        refuse(
            &format!("gh api -X POST repos/a/b/issues/1/comments -F body='@@{link}'"),
            "body:1: agent session link",
        );
        let stdin = decide("gh api -X POST repos/a/b/issues/1/comments -F body=@-", cwd)
            .expect_err("stdin field");
        assert!(stdin.contains("can't read a body"), "{stdin}");
        assert!(!stdin.contains(&link), "{stdin}");
        let missing = decide(
            "gh api -X POST repos/a/b/issues/1/comments -F body=@missing",
            cwd,
        )
        .expect_err("missing field file");
        assert!(missing.contains("can't read a body"), "{missing}");

        let query =
            "mutation($b:String!){addComment(input:{subjectId:\"X\",body:$b}){clientMutationId}}";
        refuse(
            &format!("gh api graphql -f query='{query}' -f b='{link}'"),
            "body:1: agent session link",
        );
        allow(&format!("gh api graphql -f query='{query}' -f b='ship it'"));
        refuse(
            &format!("gh api graphql -f query='{query}' -F b=@notes"),
            "body:2: agent session link",
        );
        quiet(&format!("gh api graphql -f query='{query}' -F b=@clean"));
        refuse(
            "gh api graphql -F query=@mutfile",
            "query:2: agent session link",
        );
        quiet("gh api graphql -F query=@readq");
        for name in ["mutfile", "readq"] {
            let query = std::fs::read_to_string(dir.join(name)).unwrap();
            std::fs::write(
                dir.join(format!("{name}.json")),
                json!({ "query": query }).to_string(),
            )
            .unwrap();
        }
        refuse(
            "gh api graphql --input mutfile.json",
            "body:2: agent session link",
        );
        quiet("gh api graphql --input readq.json");
        allow(&format!(
            "gh api graphql -f query='query($b:String!){{ repository(owner:\"a\",name:$b){{ id }} }}' -f b='{link}'"
        ));

        refuse(
            &format!("gh api repos/a/b/pulls/1/reviews -f body=ok -f 'comments[][body]={link}'"),
            "body:1: agent session link",
        );
        allow("gh api repos/a/b/pulls/1/reviews -f body=ok -f 'comments[][body]=ship it'");
        refuse(
            &format!("gh api repos/a/b/issues/1/comments -f body=ok -f 'comments[][title]={link}'"),
            "title:1: agent session link",
        );
        allow(&format!(
            "gh api -X POST repos/a/b/issues/1/comments -f body=ok -f assignee='{link}'"
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_quoted_backticks_are_scanned_and_unquoted_substitution_is_unreadable() {
        assert_allowed("gh issue comment 12 --body 'Fixed `foo`'");
        assert_allowed("gh pr review 4 --body 'Check `bodies.rs`'");
        assert_allowed("gh issue comment 12 --body 'cost is $(dollars)'");
        assert_allowed("gh issue comment 9 --body-file - <<'EOF'\nCheck `bodies.rs`.\nEOF\n");
        assert_allowed("gh issue comment 9 --body-file - <<EOF\nAll clean.\nEOF\n");
        assert_refused(
            &format!(
                "gh issue comment 12 --body 'Fixed `foo`\n{link}'",
                link = session_link()
            ),
            "comment:2: agent session link",
        );

        for command in [
            "gh issue comment 9 --body $(cat dirty.md)",
            "gh api -X POST repos/a/b/issues/1/comments -f body=$(cat dirty.md)",
            "gh issue comment 9 --body-file - <<EOF\n$(cat dirty.md)\nEOF\n",
            "gh issue comment 9 --body \"$(cat <<EOF\n$(cat dirty.md)\nEOF\n)\"",
            "gh issue comment 9 --body \"$(cat <<'EOF'\nok\nEOF\n)$(cat dirty.md)\"",
        ] {
            let reason = decide(command, "/tmp").expect_err(command);
            assert!(reason.contains("can't read a body"), "{command}\n{reason}");
            assert!(!reason.contains("session_"), "{reason}");
        }
    }

    #[test]
    fn unreadable_graphql_queries_stay_opaque_without_a_literal_mutation() {
        let cwd = Path::new("/tmp");
        for command in [
            "gh api graphql --input -",
            "gh api graphql --input /dev/stdin",
            "cat mut.json | gh api graphql --input -",
            "gh api graphql -F query=@-",
            "gh api graphql -f query=\"$(cat mut.graphql)\"",
            "gh api graphql -f query=`cat mut.graphql`",
            "gh api graphql -F query=@missing-d06c-query.graphql",
        ] {
            let found = bodies::publication(command, &shell::body_file_stdin(command), cwd)
                .unwrap_or_else(|error| panic!("{command}: {error}"));
            assert!(found.opaque, "{command}");
        }
        let readable = "gh api graphql -f query='query { viewer { login } }'";
        let found = bodies::publication(readable, &[], cwd).unwrap();
        assert!(!found.opaque, "{readable}");
    }

    #[test]
    fn a_missing_comment_input_is_not_a_content_denial() {
        assert_allowed("gh api repos/acme/widgets/issues/5/comments --input body.json");
    }

    #[test]
    fn the_hook_forwards_every_publish_and_skips_reads() {
        let dir = std::env::temp_dir().join(format!("gh-write-hook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        let log = dir.join("handed.log");
        std::fs::write(
            dir.join("scripts/gate-checks.sh"),
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nprintf probe\n",
                log.display()
            ),
        )
        .unwrap();
        let hook = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.claude/hooks/issue-close.sh");
        let run = |command: &str| {
            let event = serde_json::json!({"tool_input": {"command": command}}).to_string();
            let mut child = std::process::Command::new("bash")
                .arg(&hook)
                .env("CLAUDE_PROJECT_DIR", &dir)
                .env("PATH", "/usr/bin:/bin")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            std::io::Write::write_all(&mut child.stdin.take().unwrap(), event.as_bytes()).unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success(), "{command}: {output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        for command in [
            "git status",
            "echo close the door",
            "cargo test --api",
            "gh issue view 12",
            "gh run list",
            "gh pr checkout 3",
            "gh pr diff",
        ] {
            assert_eq!(run(command), "", "{command}");
        }
        assert!(!log.exists(), "a read reached gate-checks");
        for command in [
            "gh issue comment 1 --body ok",
            "gh pr review 1 --body ok",
            "gh pr create --title t --body ok",
            "gh issue edit 1 --body ok",
            "gh issue close 1",
            "gh api repos/a/b/issues/1/comments -f body=ok",
        ] {
            assert_eq!(run(command), "probe", "{command}");
        }
        let handed = std::fs::read_to_string(&log).unwrap();
        assert_eq!(handed.lines().count(), 6, "{handed}");
        assert!(handed.lines().all(|line| line == "issue-close"), "{handed}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_publishes_each_return_one_probe() {
        let dir = std::env::temp_dir().join(format!("gh-write-hook-par-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        let log = dir.join("handed.log");
        std::fs::write(
            dir.join("scripts/gate-checks.sh"),
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nprintf probe\n",
                log.display()
            ),
        )
        .unwrap();
        let hook = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.claude/hooks/issue-close.sh");
        let mut threads = Vec::new();
        for _ in 0..8 {
            let hook = hook.clone();
            let dir = dir.clone();
            threads.push(std::thread::spawn(move || {
                for _ in 0..8 {
                    let event = serde_json::json!({
                        "tool_input": {
                            "command": "gh api repos/a/b/issues/1/comments -f body=ok"
                        }
                    })
                    .to_string();
                    let mut child = std::process::Command::new("bash")
                        .arg(&hook)
                        .env("CLAUDE_PROJECT_DIR", &dir)
                        .env("PATH", "/usr/bin:/bin")
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                        .unwrap();
                    std::io::Write::write_all(&mut child.stdin.take().unwrap(), event.as_bytes())
                        .unwrap();
                    let output = child.wait_with_output().unwrap();
                    assert!(output.status.success(), "{output:?}");
                    let stdout = String::from_utf8(output.stdout).unwrap();
                    assert_eq!(stdout, "probe", "{stdout}");
                }
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        let handed = std::fs::read_to_string(&log).unwrap();
        assert_eq!(handed.lines().count(), 64, "{handed}");
        assert!(handed.lines().all(|line| line == "issue-close"), "{handed}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
