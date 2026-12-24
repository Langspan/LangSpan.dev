//! What only Codex itself can answer: which hooks it will run, and its own
//! record of a review.
use super::set::HookSet;
use crate::{install, process::bounded};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

#[derive(Deserialize)]
struct Listing {
    cwd: PathBuf,
    errors: Vec<Value>,
    hooks: Vec<ReportedHook>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportedHook {
    trust_status: String,
    command: Option<String>,
    key: Option<String>,
    current_hash: Option<String>,
    source_path: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Review {
    Waiting,
    Approved(usize),
    Unknown,
    Differs(Vec<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Approval {
    Recorded(usize),
    Nothing(Review),
    Changed,
}

/// The set's hooks that Codex wants reviewed, as `hooks.state` records them,
/// and what Codex says of the set. A hook counts only under its own key in the
/// set's own file, and waits for a yes only when the hash Codex reports is the
/// hash of what was shown.
fn waiting(rows: &[ReportedHook], set: &HookSet) -> (serde_json::Map<String, Value>, Review) {
    let file = install::resolved(&set.file);
    let recorded = super::recorded(&set.config_dir.join("config.toml")).unwrap_or_default();
    let (mut waiting, mut differs) = (serde_json::Map::new(), Vec::new());
    let mut approved = 0;
    for hook in &set.hooks {
        let key = format!("{}:{}", file.display(), hook.suffix);
        let Some(row) = rows.iter().find(|row| {
            row.key.as_deref() == Some(&key)
                && (row.source_path.as_deref()).is_some_and(|p| install::resolved(p) == file)
        }) else {
            continue;
        };
        let on_record =
            row.current_hash.is_some() && recorded.get(&key) == row.current_hash.as_ref();
        if on_record || matches!(row.trust_status.as_str(), "trusted" | "managed") {
            approved += 1;
        } else if row.current_hash.as_ref() != Some(&hook.hash)
            || row.command.as_ref() != Some(&hook.command)
        {
            differs.push(hook.event.clone());
        } else {
            waiting.insert(key, json!({"trusted_hash": hook.hash}));
        }
    }
    let review = match (differs.is_empty(), waiting.len(), approved) {
        (false, ..) => Review::Differs(differs),
        (true, 0, 0) => Review::Unknown,
        (true, 0, count) => Review::Approved(count),
        _ => Review::Waiting,
    };
    (waiting, review)
}

fn ask_codex<T: Send + 'static>(
    program: &Path,
    configure: impl FnOnce(&mut Command),
    cwd: &Path,
    deadline: Instant,
    then: impl FnOnce(&mut Ask<'_>, Vec<ReportedHook>) -> Result<T, crate::Error> + Send + 'static,
) -> Result<T, crate::Error> {
    let root = cwd.canonicalize()?;
    let inspected = root.clone();
    bounded::exchange(
        program,
        |cmd| {
            cmd.args(["--no-daemon", "app-server", "--listen", "stdio://"])
                .current_dir(&root);
            configure(cmd);
        },
        deadline,
        move |writer, reader| converse(writer, reader, &inspected, then),
    )
}

pub(crate) fn review(
    program: &Path,
    set: &HookSet,
    cwd: &Path,
    deadline: Instant,
) -> Result<Review, crate::Error> {
    let (dir, set) = (set.config_dir.clone(), set.clone());
    let configure = |cmd: &mut Command| {
        cmd.env("CODEX_HOME", dir);
    };
    ask_codex(program, configure, cwd, deadline, move |_, rows| {
        Ok(waiting(&rows, &set).1)
    })
}

/// Passes the person's yes for exactly `set` to Codex. The hooks file is read
/// again after Codex has listed its hooks; any difference approves nothing.
pub(crate) fn approve(
    program: &Path,
    set: &HookSet,
    cwd: &Path,
    deadline: Instant,
) -> Result<Approval, crate::Error> {
    let (dir, set) = (set.config_dir.clone(), set.clone());
    let configure = |cmd: &mut Command| {
        cmd.env("CODEX_HOME", dir);
    };
    ask_codex(program, configure, cwd, deadline, move |ask, rows| {
        if set.reread()?.is_some() {
            return Ok(Approval::Changed);
        }
        let (waiting, review) = waiting(&rows, &set);
        if review != Review::Waiting {
            return Ok(Approval::Nothing(review));
        }
        let count = waiting.len();
        ask(
            3,
            "config/batchWrite",
            json!({"edits":[{"keyPath":"hooks.state","value":waiting,"mergeStrategy":"upsert"}],"reloadUserConfig":true}),
        )?;
        Ok(Approval::Recorded(count))
    })
}

type Ask<'a> = dyn FnMut(u64, &str, Value) -> Result<Value, crate::Error> + 'a;

fn converse<T>(
    mut writer: impl Write,
    reader: impl Read,
    cwd: &Path,
    then: impl FnOnce(&mut Ask<'_>, Vec<ReportedHook>) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let mut lines = BufReader::new(reader.take(1024 * 1024)).lines();
    let mut ask = |id: u64, method: &str, params: Value| -> Result<Value, crate::Error> {
        writeln!(
            writer,
            "{}",
            json!({"id":id,"method":method,"params":params})
        )?;
        writer.flush()?;
        for line in &mut lines {
            let reply: Value = serde_json::from_str(&line?)?;
            if reply.get("id").and_then(Value::as_u64) == Some(id) {
                return reply
                    .get("result")
                    .cloned()
                    .ok_or_else(|| format!("Codex could not answer {method}.").into());
            }
        }
        Err(format!("Codex did not return a complete {method} reply.").into())
    };
    ask(
        1,
        "initialize",
        json!({"clientInfo":{"name":"langspan","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
    )?;
    let reply = ask(2, "hooks/list", json!({"cwds":[cwd]}))?;
    let entries: Vec<Listing> =
        serde_json::from_value(reply.get("data").cloned().unwrap_or_default())?;
    let hooks = entries
        .into_iter()
        .find(|e| e.cwd == cwd && e.errors.is_empty())
        .map(|e| e.hooks)
        .ok_or("Codex could not load hooks for this checkout.")?;
    then(&mut ask, hooks)
}
