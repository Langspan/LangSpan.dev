use crate::{
    hook_workspace::{resolve_workspace, user_hook_root},
    hosts::{port::Config, vendor::Vendor},
    install,
    process::bounded,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

#[derive(Default, Deserialize)]
struct CodexConfig {
    #[serde(default)]
    hooks: CodexHooksConfig,
}

#[derive(Default, Deserialize)]
struct CodexHooksConfig {
    #[serde(default)]
    state: BTreeMap<String, CodexHookState>,
}

#[derive(Deserialize)]
struct CodexHookState {
    trusted_hash: Option<String>,
}

pub(crate) struct CodexTrustInspection {
    pub(crate) pending: usize,
    pub(crate) already_trusted: usize,
}

pub(crate) enum TrustOutcome {
    Trusted(usize),
    AlreadyTrusted(usize),
    NoneFound,
}

pub(crate) struct TrustError {
    pub(crate) write_failed: bool,
    pub(crate) detail: crate::Error,
}

#[derive(Deserialize)]
struct Listing {
    cwd: PathBuf,
    errors: Vec<Value>,
    hooks: Vec<ReportedHook>,
}

#[derive(Deserialize)]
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

fn managed_commands(hooks_file: &Path) -> Result<(PathBuf, Vec<String>), crate::Error> {
    let source = hooks_file.canonicalize()?;
    let settings = install::read(hooks_file)?.unwrap_or_default();
    let ours = install::managed_hooks(&settings, |h| {
        install::is_user_managed_for(Vendor::Codex, h)
    })
    .iter()
    .filter_map(|h| h.get("command")?.as_str().map(str::to_owned))
    .collect();
    Ok((source, ours))
}

fn recorded_trust_hashes(codex_home: &Path) -> BTreeMap<String, String> {
    let Ok(Some(text)) = install::read_text(&codex_home.join("config.toml")) else {
        return BTreeMap::new();
    };
    let Ok(config) = toml::from_str::<CodexConfig>(&text) else {
        return BTreeMap::new();
    };
    config
        .hooks
        .state
        .into_iter()
        .filter_map(|(key, state)| Some((key, state.trusted_hash?)))
        .collect()
}

fn classify_hooks(
    hooks: Vec<ReportedHook>,
    ours: &[String],
    source: &Path,
    recorded: &BTreeMap<String, String>,
) -> (serde_json::Map<String, Value>, usize) {
    let mut pending = serde_json::Map::new();
    let mut already_trusted = 0;
    for hook in hooks {
        if !hook.command.as_ref().is_some_and(|c| ours.contains(c)) {
            continue;
        }
        let same_source = hook
            .source_path
            .as_deref()
            .and_then(|p| p.canonicalize().ok())
            .is_some_and(|p| p == source);
        if !same_source {
            continue;
        }
        if matches!(hook.trust_status.as_str(), "trusted" | "managed") {
            already_trusted += 1;
            continue;
        }
        if matches!(hook.trust_status.as_str(), "untrusted" | "modified")
            && let (Some(key), Some(hash)) = (hook.key, hook.current_hash)
        {
            if recorded.get(&key).map(String::as_str) == Some(hash.as_str()) {
                already_trusted += 1;
            } else {
                pending.insert(key, json!({"trusted_hash": hash}));
            }
        }
    }
    (pending, already_trusted)
}

pub(crate) fn inspect_langspan_hooks(
    program: &Path,
    codex_home: &Path,
    hooks_file: &Path,
    cwd: &Path,
    deadline: Instant,
) -> Result<CodexTrustInspection, crate::Error> {
    let root = cwd.canonicalize()?;
    let inspected = root.clone();
    let (source, ours) = managed_commands(hooks_file)?;
    let recorded = recorded_trust_hashes(codex_home);
    let codex_home = codex_home.to_owned();
    bounded::exchange(
        program,
        |cmd| {
            cmd.args(["--no-daemon", "app-server", "--listen", "stdio://"])
                .current_dir(&root)
                .env("CODEX_HOME", codex_home);
        },
        deadline,
        move |writer, reader| {
            converse(writer, reader, &inspected, move |_, hooks| {
                let (pending, already_trusted) = classify_hooks(hooks, &ours, &source, &recorded);
                Ok(CodexTrustInspection {
                    pending: pending.len(),
                    already_trusted,
                })
            })
        },
    )
}

pub(crate) fn trust_langspan_hooks(
    program: &Path,
    codex_home: &Path,
    hooks_file: &Path,
    cwd: &Path,
    deadline: Instant,
) -> Result<TrustOutcome, TrustError> {
    let fail = |detail: crate::Error| TrustError {
        write_failed: false,
        detail,
    };
    let root = cwd.canonicalize().map_err(|e| fail(e.into()))?;
    let inspected = root.clone();
    let (source, ours) = managed_commands(hooks_file).map_err(fail)?;
    let recorded = recorded_trust_hashes(codex_home);
    let codex_home = codex_home.to_owned();
    let writing = Arc::new(AtomicBool::new(false));
    let writing_flag = Arc::clone(&writing);
    bounded::exchange(
        program,
        |cmd| {
            cmd.args(["--no-daemon", "app-server", "--listen", "stdio://"])
                .current_dir(&root)
                .env("CODEX_HOME", codex_home);
        },
        deadline,
        move |writer, reader| {
            converse(writer, reader, &inspected, move |ask, hooks| {
                let (pending, already_trusted) = classify_hooks(hooks, &ours, &source, &recorded);
                let count = pending.len();
                if count > 0 {
                    writing_flag.store(true, Ordering::Release);
                    ask(
                        3,
                        "config/batchWrite",
                        json!({"edits":[{"keyPath":"hooks.state","value":pending,"mergeStrategy":"upsert"}],"reloadUserConfig":true}),
                    )?;
                    Ok(TrustOutcome::Trusted(count))
                } else if already_trusted > 0 {
                    Ok(TrustOutcome::AlreadyTrusted(already_trusted))
                } else {
                    Ok(TrustOutcome::NoneFound)
                }
            })
        },
    )
    .map_err(|detail| TrustError {
        write_failed: writing.load(Ordering::Acquire),
        detail,
    })
}

pub(super) fn preflight(
    program: &Path,
    home: Option<&Path>,
    cwd: &Path,
    state: &Path,
    workspace: &str,
    deadline: Instant,
) -> Result<Option<PathBuf>, crate::Error> {
    let root = cwd.canonicalize()?;
    let covered = |codex_home: Option<&Path>| {
        let inspected = root.clone();
        let hooks = bounded::exchange(
            program,
            |cmd| {
                cmd.args(["--no-daemon", "app-server", "--listen", "stdio://"])
                    .current_dir(&root);
                if let Some(home) = home {
                    cmd.env("HOME", home);
                }
                if let Some(dir) = codex_home {
                    cmd.env("CODEX_HOME", dir);
                }
            },
            deadline,
            move |writer, reader| list_hooks(writer, reader, &inspected),
        )
        .map_err(|error| {
            format!(
                "Could not inspect Codex hooks at {}: {error}",
                root.display()
            )
        })?;
        Ok::<_, crate::Error>(covers(&hooks, state, workspace, &root, deadline))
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
    Err(format!("Codex hooks do not cover {}. Install LangSpan's Codex hooks for this coordinator, enable features.hooks and review the hooks in Codex with /hooks at that path.", root.display()).into())
}

fn list_hooks(
    writer: impl Write,
    reader: impl Read,
    cwd: &Path,
) -> Result<Vec<ReportedHook>, crate::Error> {
    converse(writer, reader, cwd, |_, hooks| Ok(hooks))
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
