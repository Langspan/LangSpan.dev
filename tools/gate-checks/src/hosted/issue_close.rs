mod shell;

use crate::proc::{Captured, Failure, capture, tool};
use serde_json::{Value, json};
use shell::Word;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DEADLINE_S: f64 = 20.0;
const MAX_BODY_BYTES: u64 = 1024 * 1024;
const LATE: &str = "main CI couldn't be checked in time; try again.";

type Checked<T> = Result<T, String>;

fn concerns_us(text: &str) -> bool {
    let text = text.replace("\\\n", "");
    crate::re!(r"(?i)\bgh\b").is_match(&text)
        && crate::re!(
            r"(?i)close|\bapi\b|\bcomment\b|\breview\b|\bcreate\b|\bedit\b|\bnew\b|\bmerge\b|body-file|--body"
        )
        .is_match(&text)
}

struct Call<'a> {
    words: Vec<&'a Word>,
    flags: Vec<(&'static str, Word)>,
    stdin: Option<&'a Word>,
    repo: Option<String>,
}

fn flag(verb: &str, name: &str) -> Option<&'static str> {
    Some(match (verb, name) {
        (_, "-R" | "--repo") => "repo",
        (_, "--hostname") => "",
        ("api", "-X" | "--method") => "method",
        ("api", "-f" | "--raw-field") => "raw-field",
        ("api", "-F" | "--field") => "field",
        ("api", "--input") => "file",
        ("api", "-H" | "--header" | "-q" | "--jq" | "-t" | "--template") => "",
        ("api", "-p" | "--preview" | "--cache") => "",
        ("api", _) => return None,
        ("close", "-c" | "--comment") => "comment",
        ("close", "-r" | "--reason") => "reason",
        ("close", "--duplicate-of") => "",
        ("create" | "new", "-a" | "-l" | "-m" | "-p" | "-T" | "-B" | "-H" | "-r") => "",
        ("edit", "-m" | "-B") => "",
        ("merge", "-A") => "",
        ("release", "-n" | "--notes") => "body",
        ("release", "--notes-file") => "file",
        ("gist", "-a" | "--add") => "file",
        ("gist", "-d" | "--desc" | "-f" | "--filename") => "title",
        ("gist", "-r" | "--remove") => "",
        ("gist", _) => return None,
        ("merge", "--subject") => "title",
        (_, "-b" | "--body") => "body",
        (_, "-F" | "--body-file") => "file",
        (_, "-t" | "--title") => "title",
        _ => return None,
    })
}

type Parsed<'a> = (Vec<&'a Word>, Vec<(&'static str, Word)>);

fn subcommand(given: &[Word]) -> Vec<usize> {
    let (mut found, mut at) = (Vec::new(), 0);
    while at < given.len() && found.len() < 2 {
        let text = given[at].text.as_str();
        if !text.starts_with('-') {
            found.push(at);
        } else if text != "--" && !text.contains('=') && (text.len() == 2 || text.starts_with("--"))
        {
            at += 1;
        }
        at += 1;
    }
    found
}

fn spellings(text: &str) -> Vec<(String, &str)> {
    if text.starts_with("--") {
        let (name, value) = text.split_at(text.find('=').unwrap_or(text.len()));
        return vec![(name.to_string(), value)];
    }
    let letters = text.char_indices().skip(1);
    letters
        .take_while(|(_, letter)| *letter != '=')
        .map(|(at, letter)| (format!("-{letter}"), &text[at + letter.len_utf8()..]))
        .collect()
}

fn parse<'a>(verb: &str, args: impl Iterator<Item = &'a Word>) -> Parsed<'a> {
    let (mut words, mut flags) = (Vec::new(), Vec::new());
    let mut args = args;
    while let Some(arg) = args.next() {
        let text = arg.text.as_str();
        if text == "-" || !text.starts_with('-') {
            words.push(arg);
            continue;
        }
        for (name, value) in spellings(text) {
            if matches!(name.as_str(), "-e" | "--editor" | "-w" | "--web") {
                flags.push(("editor", Word::default()));
            }
            let Some(kind) = flag(verb, &name) else {
                continue;
            };
            let value = match value {
                "" => args.next().cloned().unwrap_or_default(),
                value => Word {
                    text: value.strip_prefix('=').unwrap_or(value).to_string(),
                    unread: arg.unread,
                },
            };
            flags.push((kind, value));
            break;
        }
    }
    (words, flags)
}

impl<'a> Call<'a> {
    fn read(command: &'a shell::Command) -> Option<Self> {
        let at = command.words.iter().position(|word| {
            let name = word.text.rsplit('/').next().unwrap_or_default();
            name.eq_ignore_ascii_case("gh") || name.eq_ignore_ascii_case("agent-gh")
        })?;
        let given = &command.words[at + 1..];
        let mut named = subcommand(given);
        let verb = match (given[*named.first()?].text.as_str(), named.get(1)) {
            ("api", _) => "api",
            ("issue" | "pr", Some(verb)) => given[*verb].text.as_str(),
            (noun @ ("release" | "gist"), Some(_)) => noun,
            _ => return None,
        };
        named.truncate(if verb == "api" { 1 } else { 2 });
        let rest = given.iter().enumerate();
        let rest = rest.filter(|(at, _)| !named.contains(at));
        let (operands, flags) = parse(verb, rest.map(|(_, word)| word));
        let words = named.iter().map(|at| &given[*at]).chain(operands).collect();
        let from_flag = flags.iter().rfind(|(name, _)| *name == "repo");
        let prefix = command.words[..at]
            .iter()
            .find_map(|word| word.text.strip_prefix("GH_REPO="));
        let repo = from_flag
            .map(|(_, word)| word.text.clone())
            .or(prefix.map(str::to_string))
            .or(std::env::var("GH_REPO").ok())
            .filter(|repo| !repo.is_empty());
        Some(Call {
            words,
            flags,
            stdin: command.stdin.as_ref(),
            repo,
        })
    }

    fn word(&self, at: usize) -> &str {
        self.words.get(at).map_or("", |word| &word.text)
    }

    fn all(&self, name: &str) -> impl Iterator<Item = &Word> {
        self.flags
            .iter()
            .filter(move |(known, _)| *known == name)
            .map(|(_, word)| word)
    }

    fn last(&self, name: &str) -> &str {
        self.all(name).last().map_or("", |word| &word.text)
    }

    fn fields(&self, cwd: &Path) -> Vec<Field> {
        let read = |(name, word): &(&'static str, Word)| {
            let (key, value) = word.text.split_once('=').unwrap_or((&word.text, ""));
            let file = match value.strip_prefix('@') {
                Some(rest) if *name == "field" && !rest.is_empty() => Some(rest),
                _ => None,
            };
            let (text, loose) = match file {
                _ if word.unread => (None, true),
                Some(rest) if rest.starts_with('@') => (Some(rest.to_string()), false),
                Some(file) => (self.file(cwd, file).ok(), true),
                None => (Some(value.to_string()), false),
            };
            Field {
                key: key.to_string(),
                text,
                loose,
            }
        };
        let fields = self.flags.iter();
        let fields = fields.filter(|(name, _)| matches!(*name, "raw-field" | "field"));
        fields.map(read).collect()
    }

    fn file(&self, cwd: &Path, name: &str) -> Result<String, std::io::ErrorKind> {
        if matches!(name, "-" | "/dev/stdin") {
            let known = self.stdin.filter(|input| !input.unread);
            return known
                .map(|input| input.text.clone())
                .ok_or(std::io::ErrorKind::Other);
        }
        let path = cwd.join(name);
        let meta = std::fs::metadata(&path).map_err(|e| e.kind())?;
        if !meta.is_file() || meta.len() > MAX_BODY_BYTES {
            return Err(std::io::ErrorKind::Other);
        }
        std::fs::read_to_string(path).map_err(|_| std::io::ErrorKind::Other)
    }
}

struct Field {
    key: String,
    text: Option<String>,
    loose: bool,
}

impl Field {
    fn writes(&self) -> bool {
        writes(self.text.as_deref())
    }
}

fn writes(query: Option<&str>) -> bool {
    query.is_none_or(|query| query.to_lowercase().contains("mutation"))
}

#[derive(Default)]
struct Found {
    texts: Vec<(&'static str, String)>,
    unread: bool,
    closes: Vec<Close>,
}

struct Close {
    repo: Option<String>,
    not_planned: bool,
    comment: String,
    issue: Option<String>,
}

fn not_planned(reason: &str) -> bool {
    reason.trim().to_lowercase().replace('_', " ") == "not planned"
}

impl Found {
    fn publish(&mut self, label: &'static str, text: Option<String>) {
        match text {
            Some(text) => self.texts.push((label, text)),
            None => self.unread = true,
        }
    }

    fn work_item(&mut self, call: &Call, cwd: &Path) {
        let label = match call.word(1) {
            "review" => "review",
            "comment" | "close" => "comment",
            "create" | "new" | "edit" | "merge" => "body",
            _ => return,
        };
        if call.word(0) == "gist" {
            self.gist_files(call, cwd);
        }
        for (name, word) in &call.flags {
            let known = (!word.unread).then(|| word.text.clone());
            match *name {
                "body" => self.publish(label, known),
                "comment" => self.publish("comment", known),
                "title" => self.publish("title", known),
                "file" => self.publish(label, known.and_then(|name| call.file(cwd, &name).ok())),
                _ => {}
            }
        }
        let body = call.all("body").chain(call.all("file")).next();
        self.unread |= body.is_none() && call.all("editor").next().is_some();
        if call.word(0) == "issue" && call.word(1) == "close" {
            self.closes.push(issue_close(call));
        }
    }

    fn gist_files(&mut self, call: &Call, cwd: &Path) {
        let edits = call.word(1) == "edit";
        let files = call.words.iter().skip(if edits { 3 } else { 2 });
        let files: Vec<_> = files
            .map(|word| (word.text.as_str(), word.unread))
            .collect();
        let piped = [("-", false)];
        let files = match files.is_empty() && !edits {
            true => &piped[..],
            false => &files,
        };
        for (name, unread) in files {
            let text = call.file(cwd, name).ok();
            self.publish("body", text.filter(|_| !unread));
        }
    }

    fn api(&mut self, call: &Call, cwd: &Path) {
        let method = call.last("method").to_uppercase();
        let fields = call.fields(cwd);
        let inputs: Vec<_> = call
            .all("file")
            .map(|word| match word.unread {
                true => Err(std::io::ErrorKind::Other),
                false => call.file(cwd, &word.text),
            })
            .collect();
        if method == "GET" || method.is_empty() && fields.is_empty() && inputs.is_empty() {
            return;
        }
        self.closes
            .extend(api_close(call, &fields, !inputs.is_empty()));
        let graphql = call.word(1) == "graphql";
        let sends_a_write = inputs.iter().any(|input| {
            let sent = input.as_ref().ok();
            let sent = sent.and_then(|text| serde_json::from_str::<Value>(text).ok());
            writes(sent.as_ref().and_then(|sent| sent["query"].as_str()))
        });
        let query = fields.iter().find(|field| field.key == "query");
        if graphql && !sends_a_write && !query.is_some_and(Field::writes) {
            return;
        }
        for Field { key, text, .. } in fields {
            let mut parts = key.rsplit(['[', ']', '.']);
            match parts.find(|part| !part.is_empty()) {
                Some("title") => self.publish("title", text),
                Some("comment") => self.publish("comment", text),
                Some("query") if graphql => self.publish("query", text),
                Some("body") => self.publish("body", text),
                _ if graphql => self.publish("body", text),
                _ => {}
            }
        }
        for input in inputs {
            match input.map(|text| serde_json::from_str(&text)) {
                Ok(Ok(value)) => self.strings(value),
                Err(std::io::ErrorKind::NotFound) => {}
                _ => self.unread = true,
            }
        }
    }

    fn strings(&mut self, value: Value) {
        match value {
            Value::String(text) => self.texts.push(("body", text)),
            Value::Array(items) => items.into_iter().for_each(|item| self.strings(item)),
            Value::Object(items) => items.into_values().for_each(|item| self.strings(item)),
            _ => {}
        }
    }
}

fn issue_close(call: &Call) -> Close {
    let issue = call.word(2);
    let url = crate::re!(r"^https?://[^/]+/([^/]+/[^/]+)/issues/(\d+)").captures(issue);
    let bare = issue.trim_start_matches('#');
    let (repo, number) = match &url {
        Some(url) => (Some(url[1].to_string()), Some(url[2].to_string())),
        None => (None, bare.parse::<u64>().ok().map(|n| n.to_string())),
    };
    let comments: Vec<_> = call.all("comment").map(|word| word.text.as_str()).collect();
    Close {
        repo: repo.or(call.repo.clone()),
        not_planned: not_planned(call.last("reason")),
        comment: comments.join(" "),
        issue: number,
    }
}

fn api_close(call: &Call, fields: &[Field], sent: bool) -> Option<Close> {
    let field = |key: &str| fields.iter().rfind(|field| field.key == key);
    let known = fields.iter().filter_map(|field| field.text.as_deref());
    let text = known.collect::<Vec<_>>().join(" ");
    let close = crate::re!(r"(?i)closeIssue|updateIssue(?:.|\n)*\bstate\s*:\s*CLOSED");
    let is_closed = |field: &Field| {
        let text = field.text.as_deref().unwrap_or("closed");
        text.trim().eq_ignore_ascii_case("closed")
    };
    if close.is_match(&text)
        || call.word(1) == "graphql"
            && (sent
                || field("query").is_some_and(|query| {
                    let any = |field: &Field| field.loose || is_closed(field);
                    query.loose || query.writes() && fields.iter().any(any)
                }))
    {
        return Some(Close {
            repo: call.repo.clone(),
            not_planned: text.contains("NOT_PLANNED"),
            comment: String::new(),
            issue: None,
        });
    }
    let path = crate::re!(r"^(?:https?://[^/]+)?/?repos/([^/]+/[^/]+)/issues/(\d+)/?$")
        .captures(call.word(1))?;
    let closed = sent || field("state").is_some_and(is_closed);
    let reason = field("state_reason").and_then(|field| field.text.as_deref());
    closed.then(|| Close {
        repo: match path[1].contains(['{', ':']) {
            true => call.repo.clone(),
            false => Some(path[1].to_string()),
        },
        not_planned: reason.is_some_and(not_planned),
        comment: String::new(),
        issue: Some(path[2].to_string()),
    })
}

fn read(command: &str, cwd: &Path) -> Checked<Found> {
    let mut found = Found::default();
    for command in &shell::commands(command)? {
        match Call::read(command) {
            Some(call) if call.word(0) == "api" => found.api(&call, cwd),
            Some(call) => found.work_item(&call, cwd),
            None => {}
        }
    }
    Ok(found)
}

struct Guard {
    cwd: PathBuf,
    deadline: Instant,
}

impl Guard {
    fn run(&self, program: &str, args: &[&str], repo: Option<&str>) -> Checked<Captured> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(LATE.into());
        }
        let mut command = tool(program);
        command
            .args(args)
            .args(repo.into_iter().flat_map(|repo| ["-R", repo]))
            .current_dir(&self.cwd);
        capture(&mut command, left).map_err(|failure| match failure {
            Failure::TimedOut => LATE.into(),
            Failure::Io(e) => format!("`{program}` did not start ({e}), so main CI is unknown."),
        })
    }

    fn git(&self, args: &[&str]) -> Checked<Option<String>> {
        let ran = self.run("git", args, None)?;
        Ok(ran.status.success().then(|| ran.stdout.trim().to_string()))
    }

    fn landing_commit(&self, comment: &str) -> Checked<(String, String)> {
        let named = |rev: &str| {
            let spec = format!("{rev}^{{commit}}");
            self.git(&["rev-parse", "--verify", "--quiet", &spec])
        };
        for word in comment.split(|c: char| !c.is_alphanumeric() && c != '_') {
            if !(7..=40).contains(&word.len()) || !word.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let Some(full) = named(word)? else {
                continue;
            };
            let on_main = ["merge-base", "--is-ancestor", &full, "origin/main"];
            if self.git(&on_main)?.is_some() {
                let label = format!("{:.12} (named in the comment)", full);
                return Ok((full, label));
            }
        }
        let head = named("origin/main")?.ok_or(
            "origin/main is unknown in this checkout; run `git fetch origin` and try again.",
        )?;
        let label = format!("origin/main head {head:.12}");
        Ok((head, label))
    }

    fn check_green(&self, repo: Option<&str>, commit: &str, label: &str) -> Checked<()> {
        let args = [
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
        ];
        let ran = self.run("gh", &args, repo)?;
        if !ran.status.success() {
            return Err(format!(
                "`gh run list` failed ({}); main CI for {label} is unknown. Run `gh auth status` and try again.",
                ran.error()
            ));
        }
        let runs: Vec<Value> = serde_json::from_str(&ran.stdout).map_err(|_| {
            format!("`gh run list` printed no list of runs; main CI for {label} is unknown.")
        })?;
        if runs.is_empty() {
            return Err(format!(
                "main has no workflow runs for {label} yet. Wait for CI, or name a pushed main head in --comment."
            ));
        }
        let mut going = Vec::new();
        let mut red = Vec::new();
        for run in &runs {
            let name = run["name"].as_str().unwrap_or("?");
            let conclusion = run["conclusion"].as_str().filter(|text| !text.is_empty());
            if run["status"] != "completed" {
                going.push(name);
            } else if conclusion != Some("success") {
                red.push(format!("{name}: {}", conclusion.unwrap_or("none")));
            }
        }
        if !going.is_empty() {
            return Err(format!(
                "main CI for {label} is still running ({}). Close the issue after it finishes green.",
                going.join(", ")
            ));
        }
        if !red.is_empty() {
            return Err(format!(
                "main CI for {label} is not green ({}). Leave the issue open until main CI passes, or close it with --reason \"not planned\" if it isn't fixed.",
                red.join("; ")
            ));
        }
        Ok(())
    }

    fn is_main_red(&self, close: &Close) -> Checked<bool> {
        let Some(issue) = &close.issue else {
            return Ok(true);
        };
        let args = ["issue", "view", issue, "--json", "labels"];
        let ran = self.run("gh", &args, close.repo.as_deref())?;
        if !ran.status.success() {
            return Err(format!(
                "`gh issue view` failed ({}), so whether #{issue} is labeled main-red is unknown. Run `gh auth status` and try again.",
                ran.error()
            ));
        }
        let seen: Value = serde_json::from_str(&ran.stdout).unwrap_or_default();
        let names: Option<Vec<&str>> = seen["labels"]
            .as_array()
            .and_then(|labels| labels.iter().map(|label| label["name"].as_str()).collect());
        let names = names.ok_or(format!("`gh issue view` printed no labels for #{issue}."))?;
        Ok(names.contains(&"main-red"))
    }
}

fn blocklist(cwd: &Path) -> Option<PathBuf> {
    match std::env::var_os("LANGSPAN_CONTENT_BLOCKLIST") {
        Some(given) => Some(PathBuf::from(given)),
        None => cwd
            .ancestors()
            .map(|dir| dir.join("scripts/content-blocklist.txt"))
            .find(|path| path.is_file()),
    }
}

fn guard(raw: &str) -> Checked<()> {
    let event: Value = serde_json::from_str(raw).unwrap_or_default();
    let command = event["tool_input"]["command"].as_str();
    if !concerns_us(command.unwrap_or(raw)) {
        return Ok(());
    }
    let command =
        command.ok_or("the hook input is unreadable and may close an issue or publish a body.")?;
    let cwd = PathBuf::from(event["cwd"].as_str().unwrap_or("."));
    let seconds = match std::env::var("ISSUE_CLOSE_GUARD_DEADLINE_S") {
        Ok(given) => given.parse::<f64>().map_err(|e| e.to_string())?,
        Err(_) => DEADLINE_S,
    };
    let deadline = Instant::now() + Duration::from_secs_f64(seconds.clamp(0.0, DEADLINE_S));
    let found = read(command, &cwd).map_err(|error| {
        format!("can't read the command ({error}); write the close as a plain command.")
    })?;
    let blocklist = blocklist(&cwd);
    let mut hits = Vec::new();
    for (name, text) in &found.texts {
        let seen = crate::content::scan_public_text(blocklist.as_deref(), name, text);
        hits.extend(seen.map_err(|e| format!("the blocklist could not be read ({e})."))?);
    }
    if !hits.is_empty() {
        return Err(hits.join(" "));
    }
    let guard = Guard { cwd, deadline };
    let mut checked = HashSet::new();
    for close in &found.closes {
        let red_issue = close.not_planned && guard.is_main_red(close)?;
        if close.not_planned && !red_issue {
            continue;
        }
        let (commit, label) = guard.landing_commit(&close.comment)?;
        if !checked.insert((close.repo.clone(), commit.clone())) {
            continue;
        }
        let green = guard.check_green(close.repo.as_deref(), &commit, &label);
        green.map_err(|reason| match (&close.issue, red_issue) {
            (_, false) => reason,
            (Some(issue), true) => format!(
                "#{issue} is labeled main-red, and closing that for any reason needs green main CI: {reason}"
            ),
            (None, true) => format!(
                "this close names no issue number, so it may be the main-red issue, and closing that for any reason needs green main CI: {reason}"
            ),
        })?;
    }
    if found.unread {
        return Err("can't read a body, title or comment this command would publish; pass it with --body or a readable --body-file.".into());
    }
    Ok(())
}

pub fn main(_args: &[String]) -> i32 {
    let mut raw = String::new();
    let read = std::io::stdin().read_to_string(&mut raw);
    let decision = read.map_err(|e| format!("the hook input is unreadable ({e})."));
    if let Err(reason) = decision.and_then(|_| guard(&raw)) {
        let answer = json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": format!("issue-close guard: {reason}"),
        }});
        print!("{answer}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_link() -> String {
        format!("https://{}/code/session_{}", "claude.ai", "0123")
    }

    fn decide(command: &str, cwd: &str) -> Result<(), String> {
        guard(&json!({"tool_input": {"command": command}, "cwd": cwd}).to_string())
    }

    fn assert_allowed(command: &str) {
        decide(command, "/tmp").unwrap_or_else(|reason| panic!("{command}: {reason}"));
    }

    fn assert_refused(command: &str, line: &str) {
        let reason = decide(command, "/tmp").expect_err(command);
        assert!(reason.contains(line), "{command}\n{reason}");
        assert!(!reason.contains(&session_link()), "{reason}");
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
    fn the_text_of_a_merge_commit_is_checked() {
        let link = session_link();
        for body in [
            format!("--body 'ok\n{link}'"),
            format!("-b 'ok\n{link}'"),
            format!("-F - <<'EOF'\nok\n{link}\nEOF"),
        ] {
            assert_refused(
                &format!("gh pr merge 5 --squash {body}"),
                "body:2: agent session link",
            );
        }
        for flag in ["-t", "--subject"] {
            assert_refused(
                &format!("gh pr merge 5 --squash {flag} '{link}'"),
                "title:1: agent session link",
            );
        }
        assert_allowed("gh pr merge 5 --squash --subject 'fix: a' --body 'It is fixed.'");
        assert_allowed("gh pr merge 5 --auto --squash");
    }

    #[test]
    fn release_notes_are_checked() {
        let link = session_link();
        for verb in ["create", "new", "edit"] {
            for notes in [
                format!("--notes 'ok\n{link}'"),
                format!("-n 'ok\n{link}'"),
                format!("--notes-file - <<'EOF'\nok\n{link}\nEOF"),
                format!("-F - <<'EOF'\nok\n{link}\nEOF"),
            ] {
                assert_refused(
                    &format!("gh release {verb} v1.2.3 {notes}"),
                    "body:2: agent session link",
                );
            }
        }
        assert_refused(
            &format!("gh release create v1.2.3 -t '{link}' -n ok"),
            "title:1: agent session link",
        );
        assert_refused(
            "gh release create v1.2.3 --notes \"$(cat notes.md)\"",
            "can't read a body",
        );
        assert_allowed("gh release create v1.2.3 app.tar.gz -t v1.2.3 --notes 'Bug fixes.'");
        assert_allowed("gh release create v1.2.3 --generate-notes");
        assert_allowed("gh release view v1.2.3");
    }

    #[test]
    fn a_flag_before_the_subcommand_does_not_hide_the_write() {
        let link = session_link();
        let dir = std::env::temp_dir().join(format!("gh-write-early-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dirty"), format!("ok\n{link}\n")).unwrap();
        let cwd = dir.to_str().unwrap();
        let json = json!({"body": link}).to_string();
        for command in [
            format!("gh --input - api repos/a/b/issues/5/comments <<'EOF'\n{json}\nEOF"),
            format!("gh --body-file - issue comment 5 <<'EOF'\n{link}\nEOF"),
            "gh --body-file dirty issue comment 5".to_string(),
            "gh issue -F dirty comment 5".to_string(),
            format!("gh --assignee bob issue create -t t -b '{link}'"),
            format!("gh -d notes gist --filename a create - <<'EOF'\n{link}\nEOF"),
        ] {
            let reason = decide(&command, cwd).expect_err(&command);
            assert!(reason.contains("agent session link"), "{command}: {reason}");
        }
        for command in [
            "gh issue --comment - close 5",
            "gh --comment done issue close 5",
            "gh -R a/b issue --reason completed close 5",
        ] {
            let found = read(command, &dir).unwrap();
            let issues: Vec<_> = found.closes.iter().map(|c| c.issue.as_deref()).collect();
            assert_eq!(issues, [Some("5")], "{command}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_text_behind_bundled_short_flags_is_checked() {
        let link = session_link();
        let piped = format!("- <<'EOF'\n{link}\nEOF");
        for command in [
            format!("gh pr merge 5 -sb '{link}'"),
            format!("gh pr merge 5 -sb'{link}'"),
            format!("gh pr merge 5 -dst '{link}'"),
            format!("gh pr merge 5 -sF {piped}"),
            format!("gh release create v1 -pn '{link}'"),
            format!("gh release create v1 -dF {piped}"),
            format!("gh pr review 5 -cb '{link}'"),
            format!("gh pr create -t t -db '{link}'"),
            format!("gh pr create -t t -lb --body '{link}'"),
        ] {
            assert_refused(&command, "agent session link");
        }
        assert_refused("gh pr create -t t -dw", "can't read a body");
        assert_allowed("gh pr merge 5 -sdb 'It is fixed.'");
        assert_allowed("gh issue create -t t -lbug -b 'It is fixed.'");
    }

    #[test]
    fn a_gist_is_checked_file_by_file() {
        let link = session_link();
        let dir = std::env::temp_dir().join(format!("gh-write-gist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("clean"), "ok\n").unwrap();
        std::fs::write(dir.join("dirty"), format!("ok\n{link}\n")).unwrap();
        let cwd = dir.to_str().unwrap();
        for command in [
            "gh gist create dirty".to_string(),
            "gh gist new clean dirty -d notes".to_string(),
            "gh gist edit 0123 dirty".to_string(),
            "gh gist edit 0123 -a dirty".to_string(),
            format!("gh gist create - <<'EOF'\nok\n{link}\nEOF"),
            format!("gh gist create <<'EOF'\nok\n{link}\nEOF"),
        ] {
            let reason = decide(&command, cwd).expect_err(&command);
            assert!(reason.contains("body:2: agent session link"), "{reason}");
        }
        let described = format!("gh gist create clean -d '{link}'");
        let reason = decide(&described, cwd).expect_err("description");
        assert!(reason.contains("title:1: agent session link"), "{reason}");
        for command in ["git log | gh gist create", "gh gist create *.md"] {
            let reason = decide(command, cwd).expect_err(command);
            assert!(reason.contains("can't read a body"), "{reason}");
        }
        for command in [
            "gh gist create --public clean -d notes",
            "gh gist edit 0123 --desc notes",
            "gh gist view 0123",
        ] {
            decide(command, cwd).unwrap_or_else(|reason| panic!("{command}: {reason}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn words_and_scripts_beside_a_clean_write_do_not_refuse_it() {
        for command in [
            "git commit -m \"$(cat <<'EOF'\nfix: source files\nEOF\n)\" && gh pr create --title t --body-file - <<'EOF'\nIt's done\nEOF",
            "git commit -m \"fix the node check\n\nbody\" && git push && gh pr create --title t --body-file - <<'EOF'\nDon't\nEOF",
            "gh pr create --title 'read the source' --body-file - <<'EOF'\nIt's done\nEOF",
            "gh issue comment 5 --body $'one\\n\\ttwo \\'three\\' \\\\ \\\"four\\\"'",
        ] {
            assert_allowed(command);
        }
        for script in [
            "python3 - <<'EOF'\nx = 1 << 2\nprint(x)\nEOF",
            "python3 - <<'EOF'\nt = t.replace(\"\"\"x `y\\n\"\"\", 'z')\nEOF",
            "node - <<'EOF'\nconst s = `a (b`;\nEOF",
            "n=$(python3 - <<'EOF'\nx = 'it\\'s'\nEOF\n)",
        ] {
            assert_allowed(&format!("{script}\ngh pr create --title t --body ok"));
        }
    }

    #[test]
    fn a_heredoc_some_command_runs_is_read_as_commands() {
        let link = session_link();
        let write = format!("gh issue comment 5 --body '{link}'");
        for (before, after) in [
            ("bash <<'EOF'\n", "\nEOF"),
            ("ssh host sh -s <<'EOF'\n", "\nEOF"),
            ("cat <<'EOF' | sudo /bin/bash -s\n", "\nEOF"),
            ("cat <<'EOF' | (cd x; bash)\n", "\nEOF"),
            (
                "cat <<'EOF' | while read -r l; do eval \"$l\"; done\n",
                "\nEOF",
            ),
            ("source <(cat <<'EOF'\n", "\nEOF\n)"),
            ("bash <(cat <<'EOF'\n", "\nEOF\n)"),
            ("eval $(cat <<'EOF'\n", "\nEOF\n)"),
            ("eval \"$(true; cat <<'EOF'\n", "\nEOF\n)\""),
            ("bash -c \"$(cat <<'EOF'\n", "\nEOF\n)\""),
            ("python3 - <<'EOF'\n", "\nEOF"),
        ] {
            assert_refused(&format!("{before}{write}{after}"), "agent session link");
        }
        for command in [
            "python3 - <<'EOF'\nrun('gh issue close 5', 1 << 2, 'it\\'s')\nEOF",
            "bash <<'EOF'\necho it's\nEOF\ngh issue comment 5 --body ok",
            "eval \"$(cat <<'EOF'\necho it's\nEOF\n)\"\ngh issue comment 5 --body ok",
        ] {
            assert_refused(command, "can't read the command");
        }
        assert_refused(
            &format!("gh issue comment 5 --body $'ok\\n{link}'"),
            "comment:2: agent session link",
        );
        assert_refused("gh issue comment 5 --body $'\\x68i'", "can't read a body");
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
            let reason = decide(command, cwd).expect_err(command);
            assert!(
                reason.contains("origin/main is unknown"),
                "{command}\n{reason}"
            );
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
            assert!(read(command, cwd).unwrap().unread, "{command}");
        }
        let readable = "gh api graphql -f query='query { viewer { login } }'";
        assert!(!read(readable, cwd).unwrap().unread, "{readable}");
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
            "gh pr merge 1 -b ok",
            "gh release new v1 -n ok",
            "gh gist new notes.md",
        ] {
            assert_eq!(run(command), "probe", "{command}");
        }
        let handed = std::fs::read_to_string(&log).unwrap();
        assert_eq!(handed.lines().count(), 9, "{handed}");
        assert!(handed.lines().all(|line| line == "issue-close"), "{handed}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
