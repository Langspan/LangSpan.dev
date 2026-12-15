mod pyjson;

use pyjson::Value;

const USAGE: &str = "Compare the repository's GitHub settings with .github/desired-settings.json.

.github/desired-settings.json records the settings and rulesets the owner chose:
merge methods, branch deletion, Actions permissions, the security features
and both rulesets. This command reads the live values with `gh api` (GET
requests only) and prints every difference. It changes nothing. To change a
setting, change it on GitHub and in the file in the same pull request.

The file holds no token or secret value, and the command prints none: the
endpoints it reads return none.

Usage: gate-checks github-drift [--settings FILE] [--observed FILE] [--dump]
  --settings FILE  the desired state (default .github/desired-settings.json)
  --observed FILE  compare with a saved observed state instead of gh api
  --dump           print the observed state in the file's format and exit
Exit status: 0 no drift, 1 drift, 2 the state couldn't be read.
";

const REPO_FIELDS: [&str; 14] = [
    "visibility",
    "default_branch",
    "allow_squash_merge",
    "allow_merge_commit",
    "allow_rebase_merge",
    "allow_auto_merge",
    "squash_merge_commit_title",
    "squash_merge_commit_message",
    "delete_branch_on_merge",
    "web_commit_signoff_required",
    "has_issues",
    "has_wiki",
    "has_discussions",
    "has_projects",
];
const RULESET_FIELDS: [&str; 5] = [
    "target",
    "enforcement",
    "conditions",
    "bypass_actors",
    "rules",
];

fn gh(path: &str, allow_missing: bool) -> Result<Option<Value>, String> {
    let out = std::process::Command::new("gh")
        .args(["api", "--method", "GET", path])
        .output()
        .map_err(|e| format!("gh api {path} failed: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        if allow_missing && stderr.contains("HTTP 404") {
            return Ok(None);
        }
        return Err(format!("gh api {path} failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    if stdout.trim().is_empty() {
        return Ok(Some(Value::Dict(Vec::new())));
    }
    pyjson::parse(&stdout).map(Some)
}

fn get(path: &str) -> Result<Value, String> {
    Ok(gh(path, false)?.unwrap_or(Value::Null))
}

fn pick(from: &Value, fields: &[&str]) -> Vec<(String, Value)> {
    fields
        .iter()
        .map(|k| ((*k).to_string(), from.field(k)))
        .collect()
}

fn observe(repo: &str) -> Result<Value, String> {
    let base = format!("repos/{repo}");
    let info = get(&base)?;
    let mut security: Vec<(String, Value)> = match info.get("security_and_analysis") {
        Some(Value::Dict(items)) => items
            .iter()
            .map(|(k, v)| (k.clone(), v.field("status")))
            .collect(),
        _ => Vec::new(),
    };
    security.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rulesets = Vec::new();
    let summaries = match get(&format!("{base}/rulesets"))? {
        Value::List(items) => items,
        _ => Vec::new(),
    };
    for summary in summaries {
        let id = match summary.field("id") {
            Value::Int(id) => id.to_string(),
            Value::Str(id) => id,
            other => pyjson::dumps(&other),
        };
        let full = get(&format!("{base}/rulesets/{id}"))?;
        let mut entry = pick(&full, &RULESET_FIELDS);
        let rules = match full.field("rules") {
            Value::List(rules) => rules
                .iter()
                .map(|r| {
                    let kind = match r.field("type") {
                        Value::Str(kind) => kind,
                        other => pyjson::dumps(&other),
                    };
                    let parameters = r
                        .get("parameters")
                        .cloned()
                        .unwrap_or(Value::Dict(Vec::new()));
                    (kind, parameters)
                })
                .fold(Vec::new(), |mut acc, (k, v)| {
                    Value::set(&mut acc, k, v);
                    acc
                }),
            _ => Vec::new(),
        };
        Value::set(&mut entry, "rules".into(), Value::Dict(rules));
        let name = match full.field("name") {
            Value::Str(name) => name,
            other => pyjson::dumps(&other),
        };
        Value::set(&mut rulesets, name, Value::Dict(entry));
    }
    let setup = get(&format!("{base}/code-scanning/default-setup"))?;
    let alerts = gh(&format!("{base}/vulnerability-alerts"), true)?.is_some();
    Ok(Value::Dict(vec![
        ("repository".into(), Value::Str(repo.into())),
        ("repo".into(), Value::Dict(pick(&info, &REPO_FIELDS))),
        ("security_and_analysis".into(), Value::Dict(security)),
        ("vulnerability_alerts".into(), Value::Bool(alerts)),
        (
            "automated_security_fixes".into(),
            get(&format!("{base}/automated-security-fixes"))?,
        ),
        (
            "private_vulnerability_reporting".into(),
            get(&format!("{base}/private-vulnerability-reporting"))?,
        ),
        (
            "code_scanning_default_setup".into(),
            Value::Dict(vec![("state".into(), setup.field("state"))]),
        ),
        (
            "actions_permissions".into(),
            get(&format!("{base}/actions/permissions"))?,
        ),
        (
            "workflow_permissions".into(),
            get(&format!("{base}/actions/permissions/workflow"))?,
        ),
        ("rulesets".into(), Value::Dict(rulesets)),
    ]))
}

fn diff(want: &Value, have: &Value, path: &str, out: &mut Vec<String>) {
    if let (Value::Dict(w), Value::Dict(h)) = (want, have) {
        let mut keys: Vec<&String> = w.iter().chain(h).map(|(k, _)| k).collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            if key.starts_with('_') {
                continue;
            }
            let at = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            match (want.get(key), have.get(key)) {
                (Some(w), None) => out.push(format!(
                    "{at}: missing on GitHub (want {})",
                    pyjson::dumps(w)
                )),
                (None, Some(h)) => out.push(format!(
                    "{at}: not in the settings file (GitHub has {})",
                    pyjson::dumps(h)
                )),
                (Some(w), Some(h)) => diff(w, h, &at, out),
                (None, None) => {}
            }
        }
    } else if want != have {
        out.push(format!(
            "{path}: want {}, GitHub has {}",
            pyjson::dumps(want),
            pyjson::dumps(have)
        ));
    }
}

fn read(path: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        let text = e.to_string();
        let text = text
            .rsplit_once(" (os error ")
            .map_or(text.as_str(), |(head, _)| head)
            .to_string();
        match e.raw_os_error() {
            Some(code) => format!("[Errno {code}] {text}: '{path}'"),
            None => format!("{text}: '{path}'"),
        }
    })?;
    pyjson::parse(&text)
}

pub fn main(args: &[String]) -> i32 {
    let mut settings_path = ".github/desired-settings.json".to_string();
    let mut observed_path = None;
    let mut dump = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--settings" if rest.len() > 0 => {
                settings_path = rest.next().cloned().unwrap_or_default()
            }
            "--observed" if rest.len() > 0 => observed_path = rest.next().cloned(),
            "--dump" => dump = true,
            _ => {
                eprint!("{USAGE}");
                return 2;
            }
        }
    }
    let state = read(&settings_path).and_then(|want| {
        let have = match &observed_path {
            Some(path) => read(path)?,
            None => match want.get("repository") {
                Some(Value::Str(repo)) => observe(repo)?,
                Some(other) => observe(&pyjson::dumps(other))?,
                None => return Err("'repository'".into()),
            },
        };
        Ok((want, have))
    });
    let (want, have) = match state {
        Ok(state) => state,
        Err(e) => {
            eprintln!("github-drift: can't read the state: {e}");
            return 2;
        }
    };
    if dump {
        println!("{}", pyjson::dumps_sorted(&have));
        return 0;
    }
    let mut lines = Vec::new();
    diff(&want, &have, "", &mut lines);
    for line in &lines {
        println!("{line}");
    }
    if !lines.is_empty() {
        eprintln!(
            "github-drift: {} difference(s) from {settings_path}. Change the setting back, or record the owner's new choice in the file.",
            lines.len()
        );
        return 1;
    }
    println!("github-drift: GitHub matches {settings_path}");
    0
}
