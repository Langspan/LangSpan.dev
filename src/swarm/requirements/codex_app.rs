//! What only Codex itself can answer: which hooks it will run, and its own
//! record of a review.
use super::{
    Fix, Requirement,
    codex_set::{HookSet, own},
};
use crate::{
    hook_workspace::{resolve_workspace, user_hook_root},
    hosts::{port::Config, vendor::Vendor},
    install::{self, user_install::detect},
    process::bounded,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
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
    event_name: String,
    enabled: bool,
    trust_status: String,
    handler_type: String,
    command: Option<String>,
    matcher: Option<String>,
    key: Option<String>,
    current_hash: Option<String>,
    source_path: Option<PathBuf>,
}

/// What Codex says about a set of hooks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Review {
    /// Codex waits for a review of some of them.
    Waiting,
    /// Codex has reviewed them: how many it reports.
    Approved(usize),
    /// Codex reports none of them.
    Unknown,
}

/// What came of a yes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Approval {
    /// Codex recorded the review of this many hooks.
    Recorded(usize),
    /// Nothing was left to approve.
    Nothing(Review),
    /// The hooks are no longer the ones that were shown, so nothing was approved.
    Changed,
}

fn event_name(event: &str) -> String {
    event.replace('_', "").to_ascii_lowercase()
}

/// The set's hooks Codex wants reviewed, as `hooks.state` records them, and
/// how many it has reviewed. A row counts only when it comes from the set's own
/// file and matches a hook that was shown.
fn waiting(rows: &[ReportedHook], set: &HookSet) -> (serde_json::Map<String, Value>, usize) {
    let file = install::resolved(&set.file);
    let recorded = super::codex::recorded(&set.config_dir.join("config.toml")).unwrap_or_default();
    let mut waiting = serde_json::Map::new();
    let mut approved = 0;
    for row in rows {
        let shown = set.hooks.iter().any(|hook| {
            event_name(&hook.event) == event_name(&row.event_name)
                && row.command.as_deref() == Some(&hook.command)
                && (row.matcher.is_none() || row.matcher == hook.matcher)
        });
        let from_file = (row.source_path.as_deref()).is_some_and(|p| install::resolved(p) == file);
        if !shown || !from_file {
            continue;
        }
        match (row.trust_status.as_str(), &row.key, &row.current_hash) {
            ("trusted" | "managed", ..) => approved += 1,
            ("untrusted" | "modified", Some(key), Some(hash)) => {
                if recorded.get(key) == Some(hash) {
                    approved += 1;
                } else {
                    waiting.insert(key.clone(), json!({"trusted_hash": hash}));
                }
            }
            _ => {}
        }
    }
    (waiting, approved)
}

fn reviewed(approved: usize) -> Review {
    match approved {
        0 => Review::Unknown,
        count => Review::Approved(count),
    }
}

/// Codex's own server in `cwd`, asked for its hooks; `then` gets them and may
/// ask more.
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

/// Asks Codex whether it waits for a review of `set`.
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
        let (waiting, approved) = waiting(&rows, &set);
        Ok(match waiting.is_empty() {
            false => Review::Waiting,
            true => reviewed(approved),
        })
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
        let (waiting, approved) = waiting(&rows, &set);
        let count = waiting.len();
        if count == 0 {
            return Ok(Approval::Nothing(reviewed(approved)));
        }
        ask(
            3,
            "config/batchWrite",
            json!({"edits":[{"keyPath":"hooks.state","value":waiting,"mergeStrategy":"upsert"}],"reloadUserConfig":true}),
        )?;
        Ok(Approval::Recorded(count))
    })
}

/// Opens Codex at its own review in `cwd` and waits until the person leaves it.
pub(crate) fn open(program: &Path, set: Option<&HookSet>, cwd: &Path) -> Result<(), crate::Error> {
    crate::process::terminal::hand_over(program, |command| {
        command.arg("--no-daemon").current_dir(cwd);
        if let Some(set) = set {
            command.env("CODEX_HOME", &set.config_dir);
        }
    })?;
    Ok(())
}

pub(in crate::swarm) fn preflight(
    program: &Path,
    home: Option<&Path>,
    cwd: &Path,
    state: &Path,
    workspace: &str,
    deadline: Instant,
) -> Result<Option<PathBuf>, crate::Error> {
    let root = cwd.canonicalize()?;
    let mut listed = Vec::new();
    let mut covered = |codex_home: Option<&Path>| {
        let configure = |cmd: &mut Command| {
            if let Some(home) = home {
                cmd.env("HOME", home);
            }
            if let Some(dir) = codex_home {
                cmd.env("CODEX_HOME", dir);
            }
        };
        listed = ask_codex(program, configure, &root, deadline, |_, hooks| Ok(hooks)).map_err(
            |error| {
                format!(
                    "Could not inspect Codex hooks at {}: {error}",
                    root.display()
                )
            },
        )?;
        Ok::<_, crate::Error>(covers(&listed, state, workspace, &root, deadline))
    };
    let explicit = home.map(|h| h.join(".codex")).or_else(|| {
        std::env::var_os("CODEX_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
    });
    if covered(explicit.as_deref())? {
        return Ok(explicit);
    }
    if explicit.is_none()
        && let Some(dir) = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex"))
        && let Ok(canonical) = dir.canonicalize()
        && canonical != dir
        && covered(Some(&canonical))?
    {
        return Ok(Some(canonical));
    }
    let home = detect::UserHome::new(home.map(Path::to_owned))?;
    Err(missing(&home, &root, state, &listed)?.into())
}

const IN_CODEX: &str =
    "Enable features.hooks and review the hooks in Codex with /hooks at that path.";

/// Why `rows` do not cover `root`, and what puts it right: install the hooks,
/// approve the ones Codex waits for, or look in Codex. A project's own hooks
/// come with the repository, so only the person reviews those.
fn missing(
    home: &detect::UserHome,
    root: &Path,
    state: &Path,
    rows: &[ReportedHook],
) -> Result<Requirement, crate::Error> {
    let vendor = Vendor::Codex;
    let settings = install::read(&home.files(vendor).hooks)?.unwrap_or_default();
    let executable = install::installed_executable(&std::env::current_exe()?)?;
    let ours = |hook: &Value| own(hook, &executable, state);
    let project = install::read(&root.join(".codex/hooks.json"))?.unwrap_or_default();
    let in_project = |hook: &Value| install::is_managed_for(vendor, hook);
    let why = format!("Codex hooks do not cover {}.", root.display());
    if !install::managed_hooks(&project, in_project).is_empty() {
        return Ok(Requirement {
            why: format!("{why} {IN_CODEX}"),
            fix: Fix::Codex(None),
        });
    }
    if !install::missing_events(vendor, &settings, ours).is_empty()
        || !install::stale_matchers(vendor, &settings, ours).is_empty()
    {
        let command = detect::install_command(vendor, home, state);
        return Ok(Requirement {
            why: format!(
                "{why} LangSpan's Codex hooks are not installed for this coordinator. Run `{command}` first."
            ),
            fix: Fix::Run(command),
        });
    }
    let set = HookSet::of(&settings, home, &executable, state)
        .filter(|set| !waiting(rows, set).0.is_empty());
    let why = match &set {
        Some(_) => why,
        None => format!(
            "{why} Enable features.hooks and review the hooks in Codex with /hooks at that path."
        ),
    };
    Ok(Requirement {
        why,
        fix: Fix::Codex(set),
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

fn covers(
    hooks: &[ReportedHook],
    state: &Path,
    workspace: &str,
    root: &Path,
    deadline: Instant,
) -> bool {
    let vendor = Vendor::Codex;
    let mut events = serde_json::Map::new();
    let mut registrations = BTreeMap::new();
    for event in vendor.hook_events() {
        let mut groups = Vec::new();
        for row in hooks.iter().filter(|row| {
            row.event_name.eq_ignore_ascii_case(event)
                && row.enabled
                && matches!(row.trust_status.as_str(), "trusted" | "managed")
                && row.handler_type == "command"
        }) {
            let Some(command) = row.command.as_deref() else {
                continue;
            };
            let entry = json!({"type":"command","command":command});
            if *registrations
                .entry(command)
                .or_insert_with(|| matches_workspace(&entry, state, workspace, root, deadline))
            {
                groups.push(json!({"hooks":[entry],"matcher":row.matcher}));
            }
        }
        events.insert(event.into(), groups.into());
    }
    let settings = json!({"hooks":events});
    install::missing_events(vendor, &settings, |_| true).is_empty()
        && install::stale_matchers(vendor, &settings, |_| true).is_empty()
}

fn matches_workspace(
    entry: &Value,
    state: &Path,
    workspace: &str,
    root: &Path,
    deadline: Instant,
) -> bool {
    let vendor = Vendor::Codex;
    let runnable = |exe: &Path, registered: &Path| {
        install::same_directory(registered, state)
            && exe
                .metadata()
                .is_ok_and(|m| crate::fs::local::is_executable(&m))
    };
    if let Some(r) = install::parse_project_hook(vendor, entry) {
        return runnable(&r.executable, &r.state_dir)
            && resolve_workspace(
                &Config::new(r.state_dir, r.workspace_id, r.root, vendor),
                root.to_str(),
                deadline,
            )
            .is_ok_and(|c| c.workspace_id == workspace && c.root == root);
    }
    install::parse_user_hook(vendor, entry).is_some_and(|r| {
        runnable(&r.executable, &r.state_dir)
            && user_hook_root(vendor, root.to_str(), deadline).is_ok_and(|path| path == root)
    })
}
