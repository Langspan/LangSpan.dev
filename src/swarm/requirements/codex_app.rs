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
    let recorded = super::codex::recorded(&set.config_dir.join("config.toml")).unwrap_or_default();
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

pub(in crate::swarm) fn preflight(
    program: &Path,
    home: Option<&Path>,
    cwd: &Path,
    state: &Path,
    workspace: &str,
    deadline: Instant,
    look: bool,
) -> Result<Option<PathBuf>, crate::Error> {
    let root = cwd.canonicalize()?;
    if look {
        let home = detect::UserHome::new(home.map(Path::to_owned))?;
        let rows = in_files(&home, &root)?;
        return match covers(&rows, state, workspace, &root, deadline) {
            true => Ok(None),
            false => Err(missing(&home, &root, state, &rows)?.into()),
        };
    }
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

/// The hooks Codex would list for `root`, from its files alone: Codex itself
/// writes to its home as soon as it starts.
fn in_files(home: &detect::UserHome, root: &Path) -> Result<Vec<ReportedHook>, crate::Error> {
    let files = home.files(Vendor::Codex);
    let recorded = super::codex::recorded(&files.mcp).unwrap_or_default();
    let turned_on = super::codex::turned_on(&files.mcp);
    let mut rows = Vec::new();
    for path in [files.hooks, root.join(".codex/hooks.json")] {
        let settings = install::read(&path)?.unwrap_or_default();
        let file = install::resolved(&path);
        rows.extend(
            super::codex::hooks_in(&settings, |_| true)
                .into_iter()
                .map(|hook| {
                    let key = format!("{}:{}", file.display(), hook.suffix);
                    let trusted = recorded.get(&key) == Some(&hook.hash);
                    ReportedHook {
                        event_name: hook.event,
                        enabled: turned_on(&key),
                        trust_status: if trusted { "trusted" } else { "untrusted" }.into(),
                        handler_type: "command".into(),
                        command: Some(hook.command),
                        matcher: hook.matcher,
                        key: Some(key),
                        current_hash: Some(hook.hash),
                        source_path: Some(file.clone()),
                    }
                }),
        );
    }
    Ok(rows)
}

fn missing(
    home: &detect::UserHome,
    root: &Path,
    state: &Path,
    rows: &[ReportedHook],
) -> Result<Requirement, crate::Error> {
    let vendor = Vendor::Codex;
    let mut settings = install::read(&home.files(vendor).hooks)?.unwrap_or_default();
    let executable = install::installed_executable(&std::env::current_exe()?)?;
    let ours = |hook: &Value| own(hook, &executable, state);
    let project = install::read(&root.join(".codex/hooks.json"))?.unwrap_or_default();
    let in_project = |hook: &Value| install::is_managed_for(vendor, hook);
    let project_hooks = install::managed_hooks(&project, in_project);
    let of_project = !project_hooks.is_empty();
    let lacking = install::missing_events(vendor, &project, in_project).join(", ");
    let again = project_hooks
        .iter()
        .find_map(|hook| install::parse_project_hook(vendor, hook))
        .filter(|_| !lacking.is_empty())
        .and_then(|hook| {
            let command = hook.command_for(vendor);
            let command = vendor.unmark(&command, false)?;
            let command = command.replacen(" hook codex ", " hooks install codex ", 1);
            Some(format!(
                " They lack {lacking}: first run `{command} --apply`."
            ))
        })
        .unwrap_or_default();
    let installed = install::missing_events(vendor, &settings, ours).is_empty()
        && install::stale_matchers(vendor, &settings, ours).is_empty();
    if !installed {
        let registration = install::UserRegistration {
            executable: executable.clone(),
            state_dir: state.to_owned(),
            share_prompt: true,
            presence: Default::default(),
            outline_reads: false,
            usage: false,
        };
        let existing = Some(settings).filter(|settings| !settings.is_null());
        settings = install::plan_user_for(vendor, existing, Some(&registration))?;
    }
    let why = format!("Codex hooks do not cover {}.{again}", root.display());
    let set = HookSet::of(&settings, home, &executable, state)
        .filter(|set| !of_project && (!installed || waiting(rows, set).1 == Review::Waiting));
    Ok(match set {
        Some(set) => Requirement {
            why,
            fix: Fix::Codex(set),
        },
        None => Requirement {
            why: format!(
                "{why} Only you can approve them, in Codex: type /hooks there and turn them on. If Codex has no /hooks, enable features.hooks first."
            ),
            fix: Fix::Open("codex", root.to_owned()),
        },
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
            && (!root.ancestors().any(|dir| dir.join(".git").exists())
                || user_hook_root(vendor, root.to_str(), deadline).is_ok_and(|path| path == root))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_hooks_from_an_older_version_name_the_missing_events_and_the_install() {
        let base = std::env::temp_dir().join(format!("ls-codex-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(".codex")).unwrap();
        let registration = install::Registration {
            executable: "/opt/bin/langspan".into(),
            state_dir: base.join("state"),
            workspace_id: "demo".into(),
            root: base.clone(),
            share_prompt: false,
            code_briefing: false,
            presence: Default::default(),
            outline_reads: true,
            usage: false,
        };
        let hooks = install::plan_for(Vendor::Codex, None, Some(&registration)).unwrap();
        let home = detect::UserHome::new(Some(base.join("home"))).unwrap();
        let why = |hooks: &Value| {
            std::fs::write(base.join(".codex/hooks.json"), hooks.to_string()).unwrap();
            let needed = missing(&home, &base, &base.join("state"), &[]).unwrap();
            assert!(matches!(needed.fix, Fix::Open("codex", _)));
            needed.why
        };
        assert!(!why(&hooks).contains("They lack"));
        let mut old = hooks;
        for event in ["SubagentStart", "SubagentStop"] {
            old["hooks"].as_object_mut().unwrap().remove(event).unwrap();
        }
        let old = why(&old);
        let command = format!(
            "`'/opt/bin/langspan' hooks install codex --state-dir {} --workspace 'demo' --root {} --prompt-summary off --code-briefing off --outline-reads on --apply`",
            install::quote(&registration.state_dir.to_string_lossy()),
            install::quote(&base.to_string_lossy())
        );
        assert!(
            old.contains("They lack SubagentStart, SubagentStop: first run"),
            "{old}"
        );
        assert!(old.contains(&command) && old.contains("/hooks"), "{old}");
        std::fs::remove_dir_all(base).unwrap();
    }
}
