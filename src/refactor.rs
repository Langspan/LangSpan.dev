//! Typed refactor operations (roadmap B20, issue #36): `refactor rename`
//! and `refactor add-parameter`.
//!
//! A rename is planned from the source index, which must hold exactly one
//! definition of the old name, none of the new one, and a complete scan;
//! and from the working tree, searched with `git grep` for every whole-word
//! mention of either name, committed or not. In a file of an indexed
//! language each identifier written as the old name is a site
//! (`langspan_graph::name_sites`); every other mention is listed and left
//! (`plan`). Without `apply` nothing is written. With it, the changed files
//! go through the hook contract as one host edit does: admitted together
//! first, so any holder or unread lines refuse all of it; written only if
//! each is still the version planned; journaled as the calling session's;
//! then observed, so the index tells peers of the rename. Names are matched,
//! not resolved: see ADR 0017.
//!
//! `add_parameter` is planned and written the same way, from one
//! definition of its name: the definition takes the new last parameter and
//! each call the default argument (`parameter`), placed by the syntax
//! tree's lists (`langspan_graph::Role`). A use that is not a call, or a
//! list that cannot take a last item, refuses `apply`.
//!
//! `move_definition` (`refactor move`) is planned and written the same
//! way: the one definition, with the comments and attributes right above
//! it, is cut from its file and appended to an existing sibling file of
//! the same language, Rust or Go (`relocate`).
//!
//! A recipe (`run_recipe`, `refactor recipe`) is a named list of these
//! steps in the state directory's `recipes/`, run in order (`recipe`).

mod parameter;
mod plan;
mod recipe;
mod relocate;

use crate::hook::{self, Config, Operation, Phase};
use crate::install::Vendor;
use langspan_core::{Command, GraphCoverage, Outcome, SymbolRef, ToolResult};
pub use parameter::Addition;
pub use plan::{FileChange, MAX_FILES, Mention, Names, Parameter, Place, Plan, Why, unified_diff};
pub(crate) use recipe::Step;
pub use recipe::{On, RecipeReport, StepKind, run as run_recipe};
pub use relocate::Relocation;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

/// The longest the search, and the admission, may take.
const BOUND: Duration = Duration::from_secs(10);
/// Definitions asked for per name: two already refuse.
const DEFINITIONS: u32 = 8;

/// A rename asked for. `session` is the LangSpan session the change is
/// journaled as, `SOURCE.HOST`; needed only with `apply`. `request_id`
/// names the write's call: the same ID again is answered as the same call,
/// so a retry after a refusal takes a new one. Without it, each run is new.
pub struct Rename<'a> {
    pub workspace: &'a str,
    pub names: Names<'a>,
    pub session: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub apply: bool,
}

/// The plan, its diff, and whether it was written.
#[derive(Debug, serde::Serialize)]
pub struct Report {
    pub plan: Plan,
    pub diff: String,
    pub applied: bool,
}

/// A parameter addition asked for; the other fields are as `Rename`'s.
pub struct AddParameter<'a> {
    pub workspace: &'a str,
    pub addition: Addition<'a>,
    pub session: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub apply: bool,
}

/// Where a refactor runs, as whom, and whether it writes.
struct Target<'a> {
    workspace: &'a str,
    session: Option<&'a str>,
    request_id: Option<&'a str>,
    apply: bool,
}

/// Plan `rename`, and with `apply` write it. An `Err` is a failure to ask
/// or read; a refusal is `plan.refused` with nothing written.
pub fn rename(state_dir: &Path, rename: &Rename) -> Result<Report, crate::Error> {
    let Names { from, to } = rename.names;
    for name in [from, to] {
        if !identifier(name) {
            return Err(format!(
                "{name:?} is not an identifier: --symbol and --to each take one name of letters, digits and _, not starting with a digit"
            )
            .into());
        }
    }
    if from == to {
        return Err("--symbol and --to name the same identifier; nothing to rename".into());
    }
    let target = Target {
        workspace: rename.workspace,
        session: rename.session,
        request_id: rename.request_id,
        apply: rename.apply,
    };
    let root = start(state_dir, &target)?;
    let (taken, _) = definitions(state_dir, rename.workspace, to)?;
    let (definitions, coverage) = definitions(state_dir, rename.workspace, from)?;
    let (files, truncated) = gather(&root, &[from, to])?;
    let plan = plan::plan(
        &rename.names,
        (&definitions, &taken),
        &coverage,
        &files,
        truncated,
    );
    let fingerprint = serde_json::json!({"rename": [from, to]});
    Ok(finish(state_dir, &target, &root, plan, fingerprint))
}

/// The longest `--parameter` or `--default`, in bytes.
const ITEM_BYTES: usize = 256;

/// Plan `add_parameter`, and with `apply` write it; as `rename`.
pub fn add_parameter(state_dir: &Path, add: &AddParameter) -> Result<Report, crate::Error> {
    let Addition {
        symbol,
        parameter,
        default,
    } = add.addition;
    if !identifier(symbol) {
        return Err(format!(
            "{symbol:?} is not an identifier: --symbol takes one name of letters, digits and _, not starting with a digit"
        )
        .into());
    }
    for (flag, item) in [("--parameter", parameter), ("--default", default)] {
        if item.trim().is_empty() || item.len() > ITEM_BYTES || item.chars().any(char::is_control) {
            return Err(format!(
                "{flag} takes one line of source text, at most {ITEM_BYTES} bytes: for example --parameter 'retries: u32' --default 3"
            )
            .into());
        }
    }
    let target = Target {
        workspace: add.workspace,
        session: add.session,
        request_id: add.request_id,
        apply: add.apply,
    };
    let root = start(state_dir, &target)?;
    let (definitions, coverage) = definitions(state_dir, add.workspace, symbol)?;
    let (files, truncated) = gather(&root, &[symbol])?;
    let plan = parameter::plan(&add.addition, &definitions, &coverage, &files, truncated);
    let fingerprint = serde_json::json!({"add_parameter": [symbol, parameter, default]});
    Ok(finish(state_dir, &target, &root, plan, fingerprint))
}

/// A move asked for; the other fields are as `Rename`'s.
pub struct Move<'a> {
    pub workspace: &'a str,
    pub relocation: Relocation<'a>,
    pub session: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub apply: bool,
}

/// Plan `move`, and with `apply` write it; as `rename`.
pub fn move_definition(state_dir: &Path, request: &Move) -> Result<Report, crate::Error> {
    let Relocation {
        symbol,
        destination,
    } = request.relocation;
    if !identifier(symbol) {
        return Err(format!(
            "{symbol:?} is not an identifier: --symbol takes one name of letters, digits and _, not starting with a digit"
        )
        .into());
    }
    let relative = !destination.is_empty()
        && !destination.starts_with('/')
        && destination
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !destination.contains(['\\', '\0']);
    if !relative {
        return Err(format!(
            "--to {destination:?} must be a path inside the workspace, relative to its root, such as src/transfer.rs"
        )
        .into());
    }
    let target = Target {
        workspace: request.workspace,
        session: request.session,
        request_id: request.request_id,
        apply: request.apply,
    };
    let root = start(state_dir, &target)?;
    let (definitions, coverage) = definitions(state_dir, request.workspace, symbol)?;
    let (files, truncated) = gather(&root, &[symbol])?;
    let joined = read(&root.join(destination));
    let plan = relocate::plan(
        &request.relocation,
        (&definitions, &coverage),
        &files,
        joined.as_deref(),
        truncated,
    );
    let fingerprint = serde_json::json!({"move": [symbol, destination]});
    Ok(finish(state_dir, &target, &root, plan, fingerprint))
}

/// The workspace's root, once the target is known to be usable.
fn start(state_dir: &Path, target: &Target) -> Result<std::path::PathBuf, crate::Error> {
    if target.apply && target.session.is_none() {
        return Err("--apply needs --session ID: the session the change is journaled as (SOURCE.HOST, as `langspan status` shows it)".into());
    }
    crate::landing::workspace_root(state_dir, target.workspace)
}

/// Each file mentioning a word, with its text; and whether there were more.
#[allow(clippy::type_complexity)]
fn gather(
    root: &Path,
    words: &[&str],
) -> Result<(Vec<(String, Option<String>)>, bool), crate::Error> {
    let (paths, truncated) = mentioning(root, words, Instant::now() + BOUND)?;
    let files = paths
        .into_iter()
        .map(|path| {
            let text = read(&root.join(&path));
            (path, text)
        })
        .collect();
    Ok((files, truncated))
}

/// The report of `plan`, written first when the target asks and nothing
/// refuses it.
fn finish(
    state_dir: &Path,
    target: &Target,
    root: &Path,
    mut plan: Plan,
    fingerprint: serde_json::Value,
) -> Report {
    let diff = unified_diff(&plan.files);
    let mut applied = false;
    if let (true, None, Some(session)) = (target.apply, &plan.refused, target.session) {
        match apply(state_dir, target, root, session, (&plan, fingerprint)) {
            Ok(()) => applied = true,
            Err(why) => plan.refused = Some(why.to_string()),
        }
    }
    Report {
        plan,
        diff,
        applied,
    }
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= langspan_graph::NAME_BYTES
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The index's definitions of `name`, and its coverage when it answered.
fn definitions(
    state_dir: &Path,
    workspace: &str,
    name: &str,
) -> Result<(Vec<SymbolRef>, GraphCoverage), crate::Error> {
    let response = crate::landing::ask(
        state_dir,
        hook::wire_id("refactor-symbol", &[workspace, name]),
        Command::GraphSymbol {
            workspace_id: workspace.into(),
            name: name.into(),
            limit: DEFINITIONS,
            detail: false,
            blind_in_scope: true,
            rank: false,
            session_id: None,
            renamed: false,
        },
    )?;
    match response.outcome {
        Outcome::Graph {
            symbols, coverage, ..
        } => Ok((symbols, coverage)),
        other => Err(format!("unexpected answer to a symbol lookup: {other:?}").into()),
    }
}

/// The working tree's files, tracked or untracked but not ignored, that
/// mention any of `words` as a whole word, in path order; and whether
/// there were more than `MAX_FILES`.
fn mentioning(
    root: &Path,
    words: &[&str],
    deadline: Instant,
) -> Result<(Vec<String>, bool), crate::Error> {
    let mut args = vec!["grep", "--untracked", "-l", "-z", "-I", "-w", "-F"];
    for word in words {
        args.extend(["-e", word]);
    }
    let (status, listing) =
        crate::git::run_with_env(root, &args, &[], deadline, (MAX_FILES + 1) * 4096)?;
    if !matches!(status.code(), Some(0 | 1)) {
        return Err(format!(
            "the working tree at {} could not be searched ({status}); check that it is a Git repository",
            root.display()
        )
        .into());
    }
    let mut paths: Vec<String> = String::from_utf8_lossy(&listing)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    paths.sort();
    let truncated = paths.len() > MAX_FILES;
    paths.truncate(MAX_FILES);
    Ok((paths, truncated))
}

/// A regular file's UTF-8 text within the index's bound; `None` otherwise.
/// A symbolic link is never read or written.
fn read(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > langspan_graph::MAX_SOURCE_BYTES as u64 {
        return None;
    }
    fs::read_to_string(path).ok()
}

/// Admit every changed file as one set, write them, and report the write
/// as the session's. `Err` says why nothing was written.
fn apply(
    state_dir: &Path,
    target: &Target,
    root: &Path,
    session: &str,
    (plan, mut input): (&Plan, serde_json::Value),
) -> Result<(), crate::Error> {
    let usage = "--session takes a session's LangSpan ID, SOURCE.HOST, as `langspan status` shows it (for example claude-code.alice)";
    let (source, host) = session.split_once('.').ok_or(usage)?;
    let vendor = Vendor::from_name(source).ok_or(usage)?;
    let workspace = target.workspace;
    let config = Config {
        budget: BOUND,
        ..Config::new(
            state_dir.to_path_buf(),
            workspace,
            root.to_path_buf(),
            vendor,
        )
    };
    let paths: Vec<String> = plan.files.iter().map(|file| file.path.clone()).collect();
    // The operation's own fields and the paths: a rename's is as it was.
    if let Some(fields) = input.as_object_mut() {
        fields.insert("paths".into(), serde_json::json!(paths));
    }
    let fresh = unique();
    let call = hook::wire_id(
        "refactor",
        &[workspace, session, target.request_id.unwrap_or(&fresh)],
    );
    let operation = |phase| Operation {
        source: source.into(),
        host_session: host.into(),
        tool_use_id: call.clone(),
        tool: "refactor".into(),
        paths: paths.clone(),
        input_fingerprint: hook::input_fingerprint("refactor", &input),
        edits: plan
            .files
            .iter()
            .map(|file| {
                (
                    file.path.clone(),
                    crate::regions::Edit::Write(file.after.clone()),
                )
            })
            .collect(),
        phase,
        mid_turn_context: false,
        parent: None,
        snapshot_unknown: false,
        shell: None,
        contents: Vec::new(),
        pre_tool_context: false,
    };
    let pre = hook::execute(operation(Phase::Pre), &config, Instant::now() + BOUND);
    if pre.coverage != "admitted" {
        return Err(format!("not admitted: {}", reason(&pre)).into());
    }
    let written = write_all(root, &plan.files);
    let result = if written.is_ok() {
        ToolResult::Succeeded
    } else {
        ToolResult::Failed
    };
    let post = hook::execute(
        operation(Phase::Post(result)),
        &config,
        Instant::now() + BOUND,
    );
    written?;
    if post.coverage != "observed" {
        return Err(format!(
            "the files were written, but the change was not recorded ({}); run `langspan doctor`",
            post.detail
        )
        .into());
    }
    Ok(())
}

/// The text a refused admission gives the model, or its detail.
fn reason(reply: &hook::Reply) -> String {
    serde_json::from_str::<serde_json::Value>(&reply.stdout)
        .ok()
        .and_then(|value| {
            value["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| format!("{} ({})", reply.detail, reply.coverage))
}

/// Write each file's planned content, only if every file is still the
/// version planned. A failed write puts back the files already written.
fn write_all(root: &Path, files: &[FileChange]) -> Result<(), crate::Error> {
    for file in files {
        if read(&root.join(&file.path)).as_deref() != Some(file.before.as_str()) {
            return Err(format!(
                "{} changed after it was read; nothing was written, so run the refactor again",
                file.path
            )
            .into());
        }
    }
    for (done, file) in files.iter().enumerate() {
        if let Err(error) = fs::write(root.join(&file.path), &file.after) {
            let not_restored: Vec<&str> = files
                .iter()
                .take(done)
                .filter(|earlier| fs::write(root.join(&earlier.path), &earlier.before).is_err())
                .map(|earlier| earlier.path.as_str())
                .collect();
            let restored = if not_restored.is_empty() {
                "the files written before it were put back".to_owned()
            } else {
                format!("these could not be put back and hold the change:{not_restored:?}")
            };
            return Err(format!("{} could not be written ({error}); {restored}", file.path).into());
        }
    }
    Ok(())
}

fn unique() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{now}-{}", std::process::id())
}
