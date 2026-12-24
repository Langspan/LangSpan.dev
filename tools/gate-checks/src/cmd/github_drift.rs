use crate::value::{dumps, show};
use serde_json::{Map, Value, json};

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
    if out.stdout.trim_ascii().is_empty() {
        return Ok(Some(json!({})));
    }
    let answer = serde_json::from_slice(&out.stdout);
    answer
        .map(Some)
        .map_err(|e| format!("gh api {path} failed: {e}"))
}

fn get(path: &str) -> Result<Value, String> {
    Ok(gh(path, false)?.unwrap_or_default())
}

fn pick(from: &Value, fields: &[&str]) -> Map<String, Value> {
    fields
        .iter()
        .map(|k| ((*k).to_string(), from[k].clone()))
        .collect()
}

fn observe(repo: &str) -> Result<Value, String> {
    let base = format!("repos/{repo}");
    let info = get(&base)?;
    let security: Map<String, Value> = info["security_and_analysis"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v["status"].clone()))
        .collect();
    let mut rulesets = Map::new();
    for summary in get(&format!("{base}/rulesets"))?
        .as_array()
        .into_iter()
        .flatten()
    {
        let full = get(&format!("{base}/rulesets/{}", show(&summary["id"])))?;
        let rules: Map<String, Value> = full["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let parameters = r.get("parameters").cloned();
                (show(&r["type"]), parameters.unwrap_or_else(|| json!({})))
            })
            .collect();
        let mut entry = pick(&full, &RULESET_FIELDS);
        entry.insert("rules".into(), rules.into());
        rulesets.insert(show(&full["name"]), entry.into());
    }
    let setup = get(&format!("{base}/code-scanning/default-setup"))?;
    Ok(json!({
        "repository": repo,
        "repo": pick(&info, &REPO_FIELDS),
        "security_and_analysis": security,
        "vulnerability_alerts": gh(&format!("{base}/vulnerability-alerts"), true)?.is_some(),
        "automated_security_fixes": get(&format!("{base}/automated-security-fixes"))?,
        "private_vulnerability_reporting": get(&format!("{base}/private-vulnerability-reporting"))?,
        "code_scanning_default_setup": {"state": setup["state"]},
        "actions_permissions": get(&format!("{base}/actions/permissions"))?,
        "workflow_permissions": get(&format!("{base}/actions/permissions/workflow"))?,
        "rulesets": rulesets,
    }))
}

fn diff(want: &Value, have: &Value, path: &str, out: &mut Vec<String>) {
    let (Value::Object(w), Value::Object(h)) = (want, have) else {
        if want != have {
            out.push(format!(
                "{path}: want {}, GitHub has {}",
                dumps(want),
                dumps(have)
            ));
        }
        return;
    };
    let keys: std::collections::BTreeSet<&String> = w.keys().chain(h.keys()).collect();
    for key in keys.into_iter().filter(|key| !key.starts_with('_')) {
        let at = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        match (w.get(key), h.get(key)) {
            (Some(w), Some(h)) => diff(w, h, &at, out),
            (Some(w), None) => out.push(format!("{at}: missing on GitHub (want {})", dumps(w))),
            (None, have) => out.push(format!(
                "{at}: not in the settings file (GitHub has {})",
                have.map(dumps).unwrap_or_default()
            )),
        }
    }
}

fn read(path: &str) -> Result<Value, String> {
    let text = crate::py::read_text(std::path::Path::new(path))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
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
                Some(repo) => observe(&show(repo))?,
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
        println!("{have:#}");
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
