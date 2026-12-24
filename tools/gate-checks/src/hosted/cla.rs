use crate::proc::{self, Captured, capture};
use crate::value::{dumps, show, truthy};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const SIGN_LINE: &str =
    "I have read and agree to the LangSpan Individual Contributor License Agreement.";
const CONTEXT: &str = "CLA";
const TARGET_URL: &str = "https://github.com/Langspan/LangSpan.dev/blob/main/CLA.md";
const SIGNATURES: &str = "signatures.json";
const INPUT_BYTES: usize = 64 * 1024 * 1024;
const PUSH_TRIES: usize = 5;
const GIT_TIMEOUT_S: u64 = 60;
const DESCRIPTION_CHARS: usize = 140;
const COMMITTER: [&str; 4] = [
    "-c",
    "user.name=github-actions[bot]",
    "-c",
    "user.email=41898282+github-actions[bot]@users.noreply.github.com",
];
const PROG: &str = "gate-checks cla";
const USAGE: &str = "usage: gate-checks cla [-h] --pull PULL --commits COMMITS --comments COMMENTS\n                       --cla CLA --work WORK --remote REMOTE\n                       [--exempt EXEMPT]\n                       [--opener-permission OPENER_PERMISSION]\n                       [--branch BRANCH]\n";
const OPTIONS: [&str; 9] = [
    "--pull",
    "--commits",
    "--comments",
    "--cla",
    "--work",
    "--remote",
    "--exempt",
    "--opener-permission",
    "--branch",
];
const REQUIRED: usize = 6;

struct Failure(String);

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Failure(text)
    }
}

type Res<T> = Result<T, Failure>;

struct Account {
    id: Value,
    login: String,
    bot: bool,
}

fn get<'v>(value: &'v Value, key: &str) -> &'v Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn is_int(value: &Value) -> bool {
    matches!(value, Value::Number(n) if !n.is_f64())
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if !x.is_f64() && !y.is_f64() => x == y,
        _ => match (as_number(a), as_number(b)) {
            (Some(x), Some(y)) => x == y,
            (None, None) => a == b,
            _ => false,
        },
    }
}

fn prefix(text: &str, chars: usize) -> &str {
    let end = text.char_indices().nth(chars).map_or(text.len(), |c| c.0);
    &text[..end]
}

fn login_ok(login: &str) -> bool {
    crate::re!(r"^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})(?:\[bot\])?\n?\z").is_match(login)
}

fn read_text(path: &str) -> Res<String> {
    let text = crate::py::read_text(Path::new(path))?;
    if text.len() > INPUT_BYTES && text.chars().count() > INPUT_BYTES {
        return Err(Failure(format!(
            "{path} is larger than {INPUT_BYTES} bytes"
        )));
    }
    Ok(text)
}

fn loads(text: &str) -> Res<Value> {
    serde_json::from_str(text).map_err(|e| {
        let shown = e.to_string();
        let what = shown
            .rsplit_once(" at line ")
            .map_or(shown.as_str(), |p| p.0);
        Failure(format!("{what}: line {} column {}", e.line(), e.column()))
    })
}

fn json_lines(path: &str) -> Res<Vec<Value>> {
    let text = read_text(path)?;
    crate::py::splitlines(&text)
        .into_iter()
        .filter(|line| !crate::py::strip(line).is_empty())
        .map(loads)
        .collect()
}

fn account(user: &Value) -> Res<Option<Account>> {
    if !user.is_object() {
        return Ok(None);
    }
    let login = match get(user, "login") {
        Value::String(s) if login_ok(s) => s.clone(),
        other => {
            return Err(Failure(format!(
                "GitHub returned an unexpected login {}",
                dumps(other)
            )));
        }
    };
    let uid = get(user, "id");
    if !is_int(uid) {
        return Err(Failure(format!(
            "GitHub returned an unexpected id for {login}"
        )));
    }
    Ok(Some(Account {
        id: uid.clone(),
        login,
        bot: get(user, "type") == "Bot",
    }))
}

fn cla_version(path: &str) -> Res<Value> {
    let text = read_text(path)?;
    let found = crate::re!(r"(?m)^Version (\d+)\b")
        .captures(&text)
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()));
    let Some(digits) = found else {
        return Err(Failure(format!("{path} has no 'Version N' line")));
    };
    let number: serde_json::Number = digits.parse().map_err(|_| {
        Failure(format!(
            "invalid literal for int() with base 10: '{digits}'"
        ))
    })?;
    Ok(Value::Number(number))
}

fn exempt_logins(text: &str) -> Res<HashSet<String>> {
    let mut names = HashSet::new();
    for name in crate::re!(r"[\s,]+").split(crate::py::strip(text)) {
        if name.is_empty() {
            continue;
        }
        if !login_ok(name) {
            return Err(Failure(format!(
                "--exempt holds {}, which is not a GitHub login",
                crate::py::repr(name)
            )));
        }
        names.insert(name.to_lowercase());
    }
    Ok(names)
}

fn is_signing(body: &Value) -> bool {
    matches!(body, Value::String(s) if crate::py::strip(s) == SIGN_LINE)
}

struct Git {
    work: PathBuf,
}

impl Git {
    fn run(&self, args: &[&str], check: bool) -> Res<Captured> {
        let said = || format!("git {}", args[..args.len().min(2)].join(" "));
        let mut command = Command::new("git");
        command.arg("-C").arg(&self.work).args(args);
        let limit = Duration::from_secs(GIT_TIMEOUT_S);
        let ran = capture(&mut command, limit).map_err(|failure| {
            Failure(match failure {
                proc::Failure::TimedOut => format!("{} took over {GIT_TIMEOUT_S} seconds", said()),
                proc::Failure::Io(e) => format!("git did not start: {e}"),
            })
        })?;
        if check && !ran.status.success() {
            let stderr = prefix(ran.stderr.trim(), 500);
            return Err(Failure(format!("{} failed: {stderr}", said())));
        }
        Ok(ran)
    }

    fn ok(&self, args: &[&str]) -> Res<Captured> {
        self.run(args, true)
    }
}

fn load(git: &Git, remote: &str, branch: &str) -> Res<Vec<Value>> {
    if !git.work.join(".git").is_dir() {
        std::fs::create_dir_all(&git.work)
            .map_err(|e| Failure(crate::py::os_error(&e, &git.work)))?;
        git.ok(&["init", "-q"])?;
    }
    let head = format!("refs/heads/{branch}");
    let listed = git.run(&["ls-remote", "--exit-code", remote, &head], false)?;
    if listed.status.code() == Some(2) {
        git.ok(&["symbolic-ref", "HEAD", &head])?;
        git.ok(&["update-ref", "-d", &head])?;
        git.ok(&["rm", "-rqf", "--ignore-unmatch", "."])?;
        return Ok(Vec::new());
    }
    if !listed.status.success() {
        return Err(Failure(format!(
            "git ls-remote {remote} failed: {}",
            prefix(crate::py::strip(&listed.stderr), 500)
        )));
    }
    git.ok(&["fetch", "-q", remote, &head])?;
    git.ok(&["checkout", "-q", "-B", branch, "FETCH_HEAD"])?;
    let path = git.work.join(SIGNATURES);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let stored = loads(&read_text(&path.to_string_lossy())?)?;
    match stored {
        Value::Array(items)
            if items
                .iter()
                .all(|s| s.is_object() && (is_int(get(s, "id")) || get(s, "id").is_boolean())) =>
        {
            Ok(items)
        }
        _ => Err(Failure(format!(
            "{SIGNATURES} on {branch} is not a JSON list of signatures with ids; repair the branch by hand"
        ))),
    }
}

fn id_key(id: &Value) -> Value {
    match id {
        Value::Bool(b) => json!(u8::from(*b)),
        other => other.clone(),
    }
}

fn contains(set: &[Value], id: &Value) -> bool {
    set.iter().any(|known| eq(known, id))
}

fn signed_ids(signatures: &[Value], version: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for s in signatures {
        let id = id_key(get(s, "id"));
        if eq(get(s, "cla_version"), version) && !contains(&out, &id) {
            out.push(id);
        }
    }
    out
}

fn new_signatures(
    comments: &[Value],
    participants: &[Value],
    signed: &[Value],
    version: &Value,
    number: &Value,
) -> Res<Vec<Value>> {
    let mut found: Vec<Value> = Vec::new();
    for comment in comments {
        let Some(who) = account(dict_get(comment, "user")?)? else {
            continue;
        };
        if who.bot || !contains(participants, &who.id) || contains(signed, &who.id) {
            continue;
        }
        if !is_signing(get(comment, "body")) || found.iter().any(|f| eq(get(f, "id"), &who.id)) {
            continue;
        }
        let url = match get(comment, "html_url") {
            Value::String(s) => Value::String(s.clone()),
            _ => Value::Null,
        };
        found.push(json!({
            "id": who.id,
            "login": who.login,
            "cla_version": version,
            "pull_request": number,
            "comment": url,
            "signed_at": get(comment, "created_at"),
        }));
    }
    Ok(found)
}

fn id_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Number(m), Value::Number(n)) if !m.is_f64() && !n.is_f64() => {
            match (m.as_i64(), n.as_i64(), m.as_u64(), n.as_u64()) {
                (Some(i), Some(j), _, _) => i.cmp(&j),
                (_, _, Some(i), Some(j)) => i.cmp(&j),
                (None, Some(_), _, _) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Less,
            }
        }
        _ => as_number(a)
            .partial_cmp(&as_number(b))
            .unwrap_or(std::cmp::Ordering::Equal),
    }
}

fn record(
    git: &Git,
    remote: &str,
    branch: &str,
    signatures: &[Value],
    added: &[Value],
) -> Res<Captured> {
    let path = git.work.join(SIGNATURES);
    let mut merged: Vec<Value> = signatures.iter().chain(added).cloned().collect();
    merged.sort_by(|a, b| {
        let ka = show(get(a, "login")).to_lowercase();
        let kb = show(get(b, "login")).to_lowercase();
        ka.cmp(&kb)
            .then_with(|| id_order(get(a, "id"), get(b, "id")))
    });
    let lines: Vec<String> = merged.iter().map(dumps).collect();
    crate::py::write_text(&path, &format!("[\n{}\n]\n", lines.join(",\n")))?;
    git.ok(&["add", SIGNATURES])?;
    let logins: Vec<String> = added.iter().map(|s| show(get(s, "login"))).collect();
    let message = format!("CLA signed by {}", logins.join(", "));
    let mut args: Vec<&str> = COMMITTER.to_vec();
    args.extend(["commit", "-q", "-m", &message]);
    git.ok(&args)?;
    let target = format!("HEAD:refs/heads/{branch}");
    git.run(&["push", "-q", remote, &target], false)
}

struct Pull<'a> {
    comments: &'a [Value],
    participants: &'a [Value],
    version: &'a Value,
    number: &'a Value,
}

fn store(git: &Git, remote: &str, branch: &str, pull: &Pull) -> Res<Vec<Value>> {
    for _ in 0..PUSH_TRIES {
        let signatures = load(git, remote, branch)?;
        let mut signed = signed_ids(&signatures, pull.version);
        let added = new_signatures(
            pull.comments,
            pull.participants,
            &signed,
            pull.version,
            pull.number,
        )?;
        if added.is_empty() {
            return Ok(signed);
        }
        let pushed = record(git, remote, branch, &signatures, &added)?;
        if pushed.status.success() {
            for s in &added {
                let id = get(s, "id").clone();
                if !contains(&signed, &id) {
                    signed.push(id);
                }
            }
            return Ok(signed);
        }
        eprintln!(
            "cla: push to {branch} refused, trying again: {}",
            prefix(crate::py::strip(&pushed.stderr), 300)
        );
    }
    Err(Failure(format!(
        "could not push to {branch} after {PUSH_TRIES} tries"
    )))
}

fn dict_get<'v>(value: &'v Value, key: &str) -> Res<&'v Value> {
    if value.is_object() {
        Ok(get(value, key))
    } else {
        Err(Failure(format!(
            "AttributeError: {} has no attribute 'get'",
            dumps(value)
        )))
    }
}

fn or_empty(value: &Value) -> Value {
    if truthy(value) {
        value.clone()
    } else {
        json!({})
    }
}

fn opener_is_admin(pull: &Value, opener_id: &Value, permission: &Value) -> Res<bool> {
    if !permission.is_object() || get(permission, "permission") != "admin" {
        return Ok(false);
    }
    let user = get(permission, "user");
    let id = get(user, "id");
    if !user.is_object() || !is_int(id) || !eq(id, opener_id) {
        return Ok(false);
    }
    let repo_id = |side: &str| -> Res<Value> {
        let part = or_empty(dict_get(pull, side)?);
        let repo = or_empty(dict_get(&part, "repo")?);
        Ok(dict_get(&repo, "id")?.clone())
    };
    let base_repo = repo_id("base")?;
    let head_repo = repo_id("head")?;
    Ok(is_int(&base_repo) && eq(&base_repo, &head_repo))
}

fn decide(
    pull: &Value,
    commits: &[Value],
    signed: &[Value],
    exempt: &HashSet<String>,
    permission: &Value,
) -> Res<(Vec<String>, Vec<String>)> {
    let mut unsigned: Vec<String> = Vec::new();
    let mut no_account = Vec::new();
    let opener = account(get(pull, "user"))?;
    let association = get(pull, "author_association");
    if association.is_array() || association.is_object() {
        let kind = if association.is_array() {
            "list"
        } else {
            "dict"
        };
        return Err(Failure(format!("TypeError: unhashable type: '{kind}'")));
    }
    let maintainer = match &opener {
        Some(who) => {
            matches!(association.as_str(), Some("OWNER" | "MEMBER"))
                || opener_is_admin(pull, &who.id, permission)?
        }
        None => false,
    };
    let mut signed = signed.to_vec();
    if maintainer && let Some(who) = &opener {
        signed.push(who.id.clone());
    }
    let mut people = vec![opener];
    for c in commits {
        let who = account(dict_get(c, "author")?)?;
        if who.is_none() && !maintainer {
            let sha = c.get("sha").map_or_else(String::new, show);
            no_account.push(prefix(&sha, 12).to_string());
        }
        people.push(who);
    }
    for who in people.into_iter().flatten() {
        if who.bot
            || contains(&signed, &who.id)
            || exempt.contains(&who.login.to_lowercase())
            || unsigned.contains(&who.login)
        {
            continue;
        }
        unsigned.push(who.login);
    }
    Ok((unsigned, no_account))
}

fn describe(unsigned: &[String], no_account: &[String]) -> (&'static str, String) {
    if unsigned.is_empty() && no_account.is_empty() {
        return (
            "success",
            "Every author has signed the CLA or is exempt.".into(),
        );
    }
    let mut parts = Vec::new();
    if !unsigned.is_empty() {
        parts.push(format!(
            "Not signed: {}. To sign, comment the line in CLA.md, then push or reopen.",
            unsigned.join(", ")
        ));
    }
    if !no_account.is_empty() {
        parts.push(format!(
            "No GitHub account for the author email of {}.",
            no_account.join(", ")
        ));
    }
    let mut text = parts.join(" ");
    if text.chars().count() > DESCRIPTION_CHARS {
        text = format!("{}…", prefix(&text, DESCRIPTION_CHARS - 1));
    }
    ("failure", text)
}

enum Parsed {
    Args(Vec<Option<String>>),
    Exit(i32),
}

fn usage_error(message: &str) -> Parsed {
    eprintln!("{USAGE}{PROG}: error: {message}");
    Parsed::Exit(2)
}

fn option_index(name: &str) -> Result<Option<usize>, Parsed> {
    if let Some(at) = OPTIONS.iter().position(|o| *o == name) {
        return Ok(Some(at));
    }
    let matches: Vec<usize> = (0..OPTIONS.len())
        .filter(|&at| OPTIONS[at].starts_with(name))
        .collect();
    match matches.as_slice() {
        [one] => Ok(Some(*one)),
        [] => Ok(None),
        many => {
            let names: Vec<&str> = many.iter().map(|&at| OPTIONS[at]).collect();
            Err(usage_error(&format!(
                "ambiguous option: {name} could match {}",
                names.join(", ")
            )))
        }
    }
}

fn parse(argv: &[String]) -> Parsed {
    let mut values: Vec<Option<String>> = vec![None; OPTIONS.len()];
    let mut extra: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let word = argv[i].as_str();
        i += 1;
        if word == "-h" || word == "--help" {
            print!(
                "{USAGE}\nRecord CLA signatures and decide the CLA status.\n\noptions:\n  -h, --help            show this help message and exit\n  --pull PULL\n  --commits COMMITS\n  --comments COMMENTS\n  --cla CLA\n  --work WORK\n  --remote REMOTE\n  --exempt EXEMPT\n  --opener-permission OPENER_PERMISSION\n  --branch BRANCH\n"
            );
            return Parsed::Exit(0);
        }
        if word == "--" {
            extra.extend(argv[i..].iter().map(String::as_str));
            break;
        }
        if !word.starts_with("--") || word.len() == 2 {
            extra.push(word);
            continue;
        }
        let (name, inline) = match word.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (word, None),
        };
        let index = match option_index(name) {
            Ok(Some(at)) => at,
            Ok(None) => {
                extra.push(word);
                continue;
            }
            Err(exit) => return exit,
        };
        let value = match inline {
            Some(v) => v,
            None => match argv.get(i) {
                Some(next) if !(next.starts_with('-') && next.len() > 1) => {
                    i += 1;
                    next.clone()
                }
                _ => {
                    return usage_error(&format!(
                        "argument {}: expected one argument",
                        OPTIONS[index]
                    ));
                }
            },
        };
        values[index] = Some(value);
    }
    let missing: Vec<&str> = (0..REQUIRED)
        .filter(|&at| values[at].is_none())
        .map(|at| OPTIONS[at])
        .collect();
    if !missing.is_empty() {
        return usage_error(&format!(
            "the following arguments are required: {}",
            missing.join(", ")
        ));
    }
    if !extra.is_empty() {
        return usage_error(&format!("unrecognized arguments: {}", extra.join(" ")));
    }
    Parsed::Args(values)
}

fn run(values: &[Option<String>]) -> Res<String> {
    let arg = |at: usize| values[at].clone().unwrap_or_default();
    let branch = values[8].clone().unwrap_or_else(|| "cla-signatures".into());
    let pull = loads(&read_text(&arg(0))?)?;
    let permission = match &values[7] {
        Some(path) if !path.is_empty() => loads(&read_text(path)?)?,
        _ => Value::Null,
    };
    let commits = json_lines(&arg(1))?;
    let comments = json_lines(&arg(2))?;
    let number = dict_get(&pull, "number")?.clone();
    if !(is_int(&number) || number.is_boolean()) {
        return Err(Failure("the pull request has no number".into()));
    }
    let count = get(&pull, "commits");
    if !eq(count, &json!(commits.len())) {
        return Err(Failure(format!(
            "the pull request has {} commits and {} were read, so some author went unchecked; run the check again",
            show(count),
            commits.len()
        )));
    }
    let version = cla_version(&arg(3))?;
    let exempt = exempt_logins(&arg(6))?;
    let mut people = vec![account(get(&pull, "user"))?];
    for c in &commits {
        people.push(account(dict_get(c, "author")?)?);
    }
    let mut participants: Vec<Value> = Vec::new();
    for who in people.into_iter().flatten() {
        if !contains(&participants, &who.id) {
            participants.push(who.id);
        }
    }
    let git = Git {
        work: PathBuf::from(arg(4)),
    };
    let facts = Pull {
        comments: &comments,
        participants: &participants,
        version: &version,
        number: &number,
    };
    let signed = store(&git, &arg(5), &branch, &facts)?;
    let (unsigned, no_account) = decide(&pull, &commits, &signed, &exempt, &permission)?;
    let (state, description) = describe(&unsigned, &no_account);
    Ok(dumps(&json!({
        "state": state,
        "context": CONTEXT,
        "description": description,
        "target_url": TARGET_URL,
    })))
}

pub fn main(args: &[String]) -> i32 {
    let values = match parse(args) {
        Parsed::Args(values) => values,
        Parsed::Exit(code) => return code,
    };
    match run(&values) {
        Ok(status) => {
            println!("{status}");
            0
        }
        Err(Failure(message)) => {
            eprintln!("cla: {message}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_long_description_is_cut_to_140_characters_with_an_ellipsis() {
        let many: Vec<String> = (0..40).map(|n| format!("user-{n}")).collect();
        let (state, text) = describe(&many, &[]);
        assert_eq!(state, "failure");
        assert_eq!(text.chars().count(), 140);
        assert!(text.ends_with('…'));
        let (state, text) = describe(&[], &[]);
        assert_eq!(state, "success");
        assert_eq!(text, "Every author has signed the CLA or is exempt.");
    }

    #[test]
    fn logins_follow_github_rules_and_exemptions_split_on_commas_or_spaces() {
        assert!(login_ok("dependabot[bot]"));
        assert!(login_ok("alice\n"));
        assert!(!login_ok("not/a-login"));
        assert!(!login_ok(&"a".repeat(40)));
        let names = exempt_logins(" x-y, Second-Maintainer\tz ").unwrap_or_default();
        let sorted: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(sorted, BTreeSet::from(["second-maintainer", "x-y", "z"]));
        assert!(exempt_logins("not/a-login").is_err());
    }

    #[test]
    fn the_status_prints_with_ascii_escapes() {
        let printed = dumps(&json!({"state": "failure", "description": "x…"}));
        assert_eq!(printed, r#"{"description": "x\u2026", "state": "failure"}"#);
    }
}
