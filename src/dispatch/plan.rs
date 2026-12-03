//! `run plan` (ADR 0063): one planner session in the chosen host drafts a
//! split of the owner's task into pieces, which LangSpan validates here and
//! then checks with `plan_work` before anything starts.

use super::Host;
use crate::Error;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// The most pieces one plan may have.
pub(crate) const MAX_PIECES: usize = 8;
const MAX_TITLE: usize = 120;
const MAX_PROMPT: usize = 8000;
const MAX_FILES: usize = 64;
const MAX_PATH: usize = 512;
/// The most output read from the planner.
const MAX_OUTPUT: u64 = 1 << 20;
/// How long the planner may take.
pub(crate) const PLANNER_TIMEOUT: Duration = Duration::from_secs(600);

/// One piece of the owner's task: what an agent will be asked to do, and the
/// files the planner expects it to change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Piece {
    pub(crate) title: String,
    pub(crate) prompt: String,
    #[serde(default)]
    pub(crate) files: Vec<String>,
}

/// What the planner is asked: read, change nothing, answer with JSON only.
pub(crate) fn planner_prompt(task: &str) -> String {
    format!(
        "You are planning work for several coding agents that will work in \
this repository at the same time. Read whatever you need. Do not change any \
file and do not run anything that changes state.\n\n\
Split the task below into 1 to {MAX_PIECES} pieces that different agents can \
work on in parallel. Prefer pieces that change different files. Each piece \
needs a short title, a prompt that tells an agent exactly what to do on its \
own, and the repository-relative paths of the files it will most likely \
change.\n\n\
Answer with only this JSON, no prose:\n\
{{\"pieces\": [{{\"title\": \"...\", \"prompt\": \"...\", \"files\": [\"path\"]}}]}}\n\n\
The task:\n{task}\n"
    )
}

/// The pieces in a planner's answer: the JSON object in its text, or in the
/// `result` field of Claude Code's JSON output, validated.
pub(crate) fn parse_pieces(output: &str) -> Result<Vec<Piece>, Error> {
    let text = match serde_json::from_str::<serde_json::Value>(output.trim()) {
        Ok(serde_json::Value::Object(map)) if map.contains_key("pieces") => output.to_owned(),
        Ok(value) => value
            .get("result")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| output.to_owned(), str::to_owned),
        Err(_) => output.to_owned(),
    };
    let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else {
        return Err("the planner's answer holds no JSON plan".into());
    };
    let json = text
        .get(start..=end)
        .ok_or("the planner's answer holds no JSON plan")?;
    #[derive(Deserialize)]
    struct Answer {
        pieces: Vec<Piece>,
    }
    let answer: Answer = serde_json::from_str(json)
        .map_err(|e| format!("the planner's plan is not the expected JSON: {e}"))?;
    validate(answer.pieces)
}

fn validate(pieces: Vec<Piece>) -> Result<Vec<Piece>, Error> {
    if pieces.is_empty() || pieces.len() > MAX_PIECES {
        return Err(format!(
            "the plan has {} pieces; it needs 1 to {MAX_PIECES}",
            pieces.len()
        )
        .into());
    }
    let mut out = Vec::new();
    for (i, piece) in pieces.into_iter().enumerate() {
        let n = i + 1;
        let title = crate::text::clean(&piece.title, MAX_TITLE);
        if title.is_empty() {
            return Err(format!("piece {n} has no title").into());
        }
        let prompt = piece.prompt.trim().to_owned();
        if prompt.is_empty() || prompt.len() > MAX_PROMPT {
            return Err(format!("piece {n}'s prompt must have 1 to {MAX_PROMPT} bytes").into());
        }
        if piece.files.len() > MAX_FILES {
            return Err(format!("piece {n} names more than {MAX_FILES} files").into());
        }
        let mut files = Vec::new();
        for file in piece.files {
            let path = Path::new(&file);
            let escapes = path.is_absolute()
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir));
            // Control, bidirectional and zero-width characters would print
            // as something else on the owner's terminal.
            let hidden = crate::text::clean(&file, MAX_PATH) != file;
            if file.is_empty() || file.len() > MAX_PATH || escapes || hidden || file.contains('\0')
            {
                return Err(format!(
                    "piece {n} names {file:?}, which is not a path inside the checkout"
                )
                .into());
            }
            if !files.contains(&file) {
                files.push(file);
            }
        }
        out.push(Piece {
            title,
            prompt,
            files,
        });
    }
    Ok(out)
}

/// The planner's command line: read-only, the prompt on standard input.
pub(crate) fn planner(host: Host, model: &str) -> Result<Command, Error> {
    match host {
        Host::ClaudeCode => {
            let mut command = Command::new(host.program());
            command.args([
                "-p",
                "--permission-mode",
                "plan",
                "--output-format",
                "json",
                "--model",
                model,
                // The user's own settings only: a repository's project or
                // local settings can define hooks, which run even in plan
                // mode, and the planner reads untrusted repository content.
                "--setting-sources",
                "user",
            ]);
            Ok(command)
        }
        Host::Codex | Host::Cursor => Err(format!(
            "planning with {} comes in a later release; plan with --host claude-code",
            host.program()
        )
        .into()),
    }
}

/// Run the planner in `root` and return its validated pieces.
pub(crate) fn draft(host: Host, model: &str, root: &Path, task: &str) -> Result<Vec<Piece>, Error> {
    let task = task.trim();
    if task.is_empty() {
        return Err("--task needs the work to plan".into());
    }
    let mut command = planner(host, model)?;
    command
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", host.program()))?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(planner_prompt(task).as_bytes())?;
    }
    let mut stdout = child.stdout.take().ok_or("the planner has no output")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut stdout).take(MAX_OUTPUT).read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + PLANNER_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "the planner did not answer within {} minutes",
                PLANNER_TIMEOUT.as_secs() / 60
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let bytes = reader.join().map_err(|_| "the planner's output was lost")?;
    if !status.success() {
        return Err(format!("{} exited with {status} while planning", host.program()).into());
    }
    parse_pieces(&String::from_utf8_lossy(&bytes))
}

/// Where plans are kept for `run start`, owner-only, under the state directory.
const DIR: &str = "runs";

/// Keep a checked plan as JSON in the state directory and return its path.
pub(crate) fn save(
    state_dir: &Path,
    plan: &serde_json::Value,
) -> Result<std::path::PathBuf, Error> {
    let dir = state_dir.join(DIR);
    crate::local::private_directory(&dir)?;
    let path = dir.join(format!("plan-{}.json", crate::clock::now_ms()));
    let mut file =
        crate::local::new_private_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(serde_json::to_string_pretty(plan)?.as_bytes())?;
    Ok(path)
}

/// `run plan` (ADR 0063): draft the pieces with one read-only planner in
/// `host`, have the coordinator join those that would collide, keep the
/// checked plan, and return it as people read it and as JSON.
pub fn run(
    state_dir: &Path,
    workspace: &str,
    root: &Path,
    task: &str,
    host: Host,
    model: &str,
) -> Result<(String, serde_json::Value), Error> {
    // The split is checked by the coordinator: find it before the planner
    // spends anything.
    if !crate::client::accepts(state_dir, Instant::now() + Duration::from_secs(2)) {
        return Err(format!(
            "the coordinator at {} is not running; start it with langspan daemon, then plan again",
            state_dir.display()
        )
        .into());
    }
    let pieces = draft(host, model, root, task)?;
    let units = pieces
        .iter()
        .enumerate()
        .map(|(i, piece)| langspan_core::PlanUnit {
            id: (i + 1).to_string(),
            paths: piece.files.clone(),
            symbols: Vec::new(),
        })
        .collect();
    let request = crate::protocol::Request::new(
        "read",
        langspan_core::Command::PlanWork {
            workspace_id: workspace.to_owned(),
            units,
        },
    );
    let checked = match crate::client::call(state_dir, &request)?.outcome {
        outcome @ langspan_core::Outcome::PlanWork { .. } => outcome,
        langspan_core::Outcome::Error { code, message } => {
            return Err(format!("{code}: {message}").into());
        }
        _ => {
            return Err(
                "the coordinator did not answer with a plan; restart it after upgrading LangSpan"
                    .into(),
            );
        }
    };
    let mut value =
        serde_json::json!({"task": task, "host": host, "pieces": pieces, "check": checked});
    let saved = save(state_dir, &value)?;
    value["plan"] = saved.to_string_lossy().into_owned().into();
    let text = format!(
        "{}Saved the plan: {}\n",
        describe(&pieces, &checked),
        saved.display()
    );
    Ok((text, value))
}

/// The checked plan as people read it: each group is one agent.
fn describe(pieces: &[Piece], checked: &langspan_core::Outcome) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let langspan_core::Outcome::PlanWork {
        groups,
        live,
        by_files_only,
        ..
    } = checked
    else {
        return out;
    };
    let _ = writeln!(
        out,
        "{} pieces in {} groups; each group is one agent",
        pieces.len(),
        groups.len()
    );
    for (n, group) in groups.iter().enumerate() {
        let _ = writeln!(out, "Group {}", n + 1);
        for id in group {
            let piece = id
                .parse::<usize>()
                .ok()
                .and_then(|i| pieces.get(i.saturating_sub(1)));
            if let Some(piece) = piece {
                let _ = writeln!(out, "  {id}. {}  {}", piece.title, piece.files.join(", "));
            }
        }
    }
    for held in live {
        let _ = writeln!(
            out,
            "Held now: {} (piece {}) by {}",
            crate::text::clean(&held.path, MAX_PATH),
            crate::text::clean(&held.unit, MAX_TITLE),
            crate::text::clean(&held.holder, MAX_TITLE)
        );
    }
    if *by_files_only {
        out.push_str("Grouped by shared files only: the source index was unavailable.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_read_from_text_or_claude_json_and_validated() {
        let plan = r#"{"pieces": [{"title": "Backoff", "prompt": "Add backoff.", "files": ["src/retry.rs", "src/retry.rs"]}]}"#;
        let pieces = parse_pieces(plan).unwrap();
        assert_eq!(pieces[0].files, ["src/retry.rs"]);
        let wrapped =
            serde_json::json!({"type": "result", "result": format!("Here it is:\n{plan}\nDone.")});
        assert_eq!(parse_pieces(&wrapped.to_string()).unwrap(), pieces);
        for (bad, why) in [
            ("no json here", "holds no JSON"),
            (r#"{"pieces": []}"#, "1 to 8"),
            (r#"{"pieces": [{"title": " ", "prompt": "x"}]}"#, "no title"),
            (
                r#"{"pieces": [{"title": "t", "prompt": ""}]}"#,
                "prompt must",
            ),
            (
                r#"{"pieces": [{"title": "t", "prompt": "x", "files": ["../etc/passwd"]}]}"#,
                "not a path inside",
            ),
            (
                r#"{"pieces": [{"title": "t", "prompt": "x", "files": ["/etc/passwd"]}]}"#,
                "not a path inside",
            ),
        ] {
            let error = parse_pieces(bad).unwrap_err().to_string();
            assert!(error.contains(why), "{bad}: {error}");
        }
        assert!(planner(Host::Codex, "m").is_err());
        assert!(planner_prompt("Add backoff").ends_with("The task:\nAdd backoff\n"));
    }
}
