//! `langspan doctor`: what would explain why nothing is being coordinated.

use super::{ask, render::coverage_text};
#[cfg(unix)]
use crate::ipc::client;
use crate::person::diagnostics::findings_json;
use crate::swarm::requirements::codex as codex_trust;
use crate::{install::user_install::detect::UserHome, protocol::PROTOCOL_VERSION};
use in_use::InUse;
use langspan_core::{Command, Outcome};
use std::path::PathBuf;

mod build_report;
mod in_use;
mod others;
mod stale_copy;
mod state_split;

const REQUIRED_STATUS_PARTS: &[&str] = &[
    "workspaces",
    "workspace_git",
    "remote_peers",
    "scan_failures",
    "adoptions",
    "activity",
];

/// Everything that would explain "why is nothing being coordinated": is the
/// coordinator reachable, are hooks installed and pointing at it, is each
/// workspace being scanned and indexed, is publication working. Exit 0 only
/// when nothing needs attention.
pub fn doctor(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    home: &UserHome,
    every_workspace: bool,
    json: bool,
) -> Result<u8, crate::Error> {
    let findings = findings(state_dir, root, home, every_workspace, CHAIN_TIME)?;
    Ok(report(&findings, json))
}

/// Preview or safely restore working copies that lack lines `HEAD` gained,
/// saving each leftover edit under `state_dir/backups/` before restoring `HEAD`.
pub fn restore(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    paths: &[&str],
    apply: bool,
    json: bool,
) -> Result<u8, crate::Error> {
    stale_copy::restore(state_dir, root, paths, apply, json)
}

fn status_failure(
    state_dir: &std::path::Path,
    home: &UserHome,
    error: crate::ipc::client::ClientError,
) -> String {
    let directory = state_dir.display();
    match error {
        crate::ipc::client::ClientError::Refused(detail) if detail.contains("state owner") => {
            format!(
                "Coordinator at {directory} reports {detail}. Run `langspan doctor` again to check whether the queue has drained. A restart ends active leases."
            )
        }
        error if accepts_connections(state_dir) => format!(
            "Coordinator at {directory} accepts connections but does not answer: {error}. It is running but stuck; restart it: {}.",
            restart_hint(home, state_dir, None)
        ),
        error if matches!(crate::ipc::client::running(state_dir), Ok(true)) => {
            format!("Coordinator not ready at {directory}: {error}.")
        }
        error => format!(
            "Coordinator not reachable at {directory}: {error}. Run `langspan setup` to install it as a login service, or start it with `langspan daemon`. Until then a hook starts one when it finds none, unless LANGSPAN_AUTOSTART=off or a login service is installed for it."
        ),
    }
}

const CHAIN_TIME: std::time::Duration = std::time::Duration::from_secs(1);

/// What `doctor` found, each as whether it is fine and what it says. Reads
/// only; `langspan_doctor` returns it over MCP (ADR 0025).
pub fn all_findings(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    home: &UserHome,
) -> Result<Vec<(bool, String)>, crate::Error> {
    findings(state_dir, root, home, false, CHAIN_TIME)
}

/// The workspace of `root` or of the current folder comes first and in full.
pub(crate) fn findings(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    home: &UserHome,
    every_workspace: bool,
    chain_time: std::time::Duration,
) -> Result<Vec<(bool, String)>, crate::Error> {
    let mut first: Vec<(bool, String)> = Vec::new();
    let mut findings: Vec<(bool, String)> = Vec::new();
    let mut note = |ok: bool, text: String| findings.push((ok, text));
    #[cfg(unix)]
    note(
        true,
        match crate::tmux::Tmux::detect(state_dir) {
            Ok(_) => "Claude Code swarms: tmux is ready.".into(),
            Err(error) => format!("Optional Claude Code swarms are unavailable: {error}"),
        },
    );
    note(
        true,
        format!(
            "Source index languages: {}. Other source files are listed by `langspan graph blind-spots`.",
            langspan_graph::Language::ALL
                .iter()
                .map(|language| language.name())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let mut in_use: Option<InUse> = None;
    let mut index_pending = false;
    let mut running: Option<(String, u32)> = None;
    let mut binaries: Vec<(String, PathBuf)> = Vec::new();
    let coordinator_state = match crate::ipc::client::status_with(
        |command| {
            let request = crate::protocol::Request::new("read", command);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
            crate::ipc::client::call_until(state_dir, &request, deadline).map(|reply| reply.outcome)
        },
        REQUIRED_STATUS_PARTS,
    ) {
        Err(error) => {
            note(false, status_failure(state_dir, home, error));
            None
        }
        Ok((state, _)) => {
            in_use = Some(InUse::new(&state));
            note(
                true,
                format!(
                    "Coordinator reachable, generation {}, protocol {PROTOCOL_VERSION}.",
                    state.generation()
                ),
            );
            let ((ok, text), answered) = version_of_the_running(state_dir, home);
            note(ok, text);
            running = answered;
            let stale = state
                .sessions()
                .values()
                .filter(|session| session.generation != state.generation())
                .count();
            note(
                true,
                format!(
                    "{} live or recent session(s) registered since it started; {stale} from before it restarted are not coordinated until they act again.",
                    state.sessions().len() - stale
                ),
            );
            if state.workspaces().is_empty() {
                note(
                    true,
                    "No workspace yet. Start an agent session in a Git repository; its first hook registers one."
                        .into(),
                );
            }
            let shown = others::shown(&state, root, every_workspace);
            index_pending = workspace_status_findings(state_dir, &state, &shown, |ok, text| {
                first.push((ok, text));
            });
            first.extend(stale_copy::workspace_findings(state_dir, &state, &shown));
            first.extend(others::findings(&state, &shown, root));
            Some(state)
        }
    };
    let verify_deadline = index_pending.then(|| std::time::Instant::now() + chain_time);
    for (ok, text) in state_dir_findings(state_dir, verify_deadline) {
        note(ok, text);
    }
    if let Some(root) = root {
        use crate::install::{self, Vendor};
        let mut shell_hooks = false;
        for vendor in Vendor::ALL {
            let path = root.join(vendor.project_hook_files()[0]);
            let (managed, missing, stale): (Vec<install::Registration>, Vec<&str>, Vec<&str>) =
                match install::read(&path) {
                    Err(error) => {
                        note(false, format!("{}: {error}", path.display()));
                        continue;
                    }
                    Ok(None) => (Vec::new(), Vec::new(), Vec::new()),
                    Ok(Some(settings)) => {
                        let ours = |hook: &serde_json::Value| install::is_managed_for(vendor, hook);
                        for problem in project_hook_findings(vendor, &settings, &path, root, home) {
                            note(false, problem);
                        }
                        (
                            install::managed_hooks(&settings, ours)
                                .iter()
                                .filter_map(|hook| install::parse_project_hook(vendor, hook))
                                .collect(),
                            install::missing_events(vendor, &settings, ours),
                            install::stale_matchers(vendor, &settings, ours),
                        )
                    }
                };
            if managed.is_empty() && vendor == Vendor::Antigravity {
                continue;
            }
            if managed.is_empty() {
                note(
                    false,
                    format!(
                        "{} hooks are not installed in {}. Run `langspan hooks install {} --workspace ID --root {} --apply`.",
                        vendor.name(),
                        root.display(),
                        vendor.name(),
                        root.display()
                    ),
                );
                continue;
            }
            let points_here = managed
                .iter()
                .all(|hook| install::same_directory(&hook.state_dir, state_dir));
            let exists = managed.iter().all(|hook| hook.executable.is_file());
            for hook in &managed {
                if install::same_directory(&hook.state_dir, state_dir) {
                    binaries.push((
                        format!("Hooks ({}) in {}", vendor.name(), root.display()),
                        hook.executable.clone(),
                    ));
                }
            }
            note(
                points_here && exists && missing.is_empty() && stale.is_empty(),
                format!(
                    "{} hooks installed for {} event(s){}{}{}{}{}",
                    vendor.name(),
                    managed.len(),
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; not for {}, which an install from an earlier version leaves out: run `langspan hooks install {} --workspace ID --root {} --apply` again",
                            missing.join(", "),
                            vendor.name(),
                            root.display()
                        )
                    },
                    if stale.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; {}: {}, so tools LangSpan handles are not coordinated: run `langspan hooks install {} --workspace ID --root {} --apply` again",
                            stale.join(", "),
                            STALE_MATCHER,
                            vendor.name(),
                            root.display()
                        )
                    },
                    if exists {
                        String::new()
                    } else {
                        format!(
                            "; the installed executable no longer exists, so they do nothing: run `langspan hooks install {} --workspace ID --root {} --apply` again",
                            vendor.name(),
                            root.display()
                        )
                    },
                    if points_here {
                        ""
                    } else {
                        "; they use a different state directory than this command, so they talk to a different coordinator"
                    },
                    match vendor {
                        Vendor::Codex =>
                            ". Codex runs project hooks only after you approve them in its own review.",
                        Vendor::Antigravity =>
                            ". Antigravity: hooks verified on a real host, agy 1.5.14 (ADR 0035); `/hooks` in its CLI lists the hooks it loaded.",
                        Vendor::ClaudeCode => ".",
                    }
                ),
            );
            let here = managed
                .iter()
                .filter(|hook| install::same_directory(&hook.state_dir, state_dir))
                .map(|hook| (hook.workspace_id.as_str(), hook.root.as_path()));
            for text in in_use
                .iter()
                .flat_map(|in_use| in_use.misbound(vendor.name(), here.clone()))
            {
                note(false, text);
            }
            if let Some(mcp) = vendor.project_mcp_file() {
                let name = vendor.name();
                let mcp = root.join(mcp);
                match install::read_mcp(vendor, &mcp).map(|config| {
                    config
                        .as_ref()
                        .and_then(|config| config.get("mcpServers"))
                        .and_then(|servers| servers.get(crate::install::user_install::SERVER_NAME))
                        .map(crate::install::user_install::parse_claude_entry)
                }) {
                    Err(error) => note(false, format!("{}: {error}", mcp.display())),
                    Ok(None) => note(
                        false,
                        format!(
                            "{name}: the MCP server is not registered in {}; run `langspan hooks install {name} --workspace ID --root {} --apply`.",
                            mcp.display(),
                            root.display()
                        ),
                    ),
                    Ok(Some(None)) => note(
                        false,
                        format!(
                            "{name}: an MCP server named `langspan` is registered in {} but LangSpan did not write it.",
                            mcp.display()
                        ),
                    ),
                    Ok(Some(Some(server))) => note(
                        {
                            let here = install::same_directory(&server.state_dir, state_dir);
                            if here {
                                binaries.push((
                                    format!("MCP server ({name}) in {}", mcp.display()),
                                    server.executable.clone(),
                                ));
                            }
                            here && server.executable.is_file()
                        },
                        format!(
                            "{name}: MCP server `langspan` registered in {}, state directory {}.",
                            mcp.display(),
                            server.state_dir.display()
                        ),
                    ),
                }
                let (ok, text) = skill_finding(
                    vendor,
                    &crate::cli::skill::project_path(vendor, root),
                    &format!(
                        "langspan hooks install {name} --workspace ID --root {} --skill --apply",
                        root.display()
                    ),
                );
                note(ok, text);
            }
            shell_hooks = true;
        }
        if shell_hooks {
            note(
                true,
                "Shell commands (Bash) are covered partly: a write is refused before it runs only for literal forms such as `> file`, `sed -i` or `mv`; other commands' changes are found afterwards by comparing Git status, and are not recorded when that comparison is incomplete (ADR 0011).".into(),
            );
        }
        for (ok, text) in worktree_install_findings(state_dir, root) {
            note(ok, text);
        }
        for (ok, text) in build_report::findings(root) {
            note(ok, text);
        }
    }
    if std::env::var_os("GROK_HOOK_EVENT").is_some_and(|event| !event.is_empty()) {
        note(true, "warning: GROK_HOOK_EVENT is set. Unset it before starting Claude Code so LangSpan's hooks can run.".into());
    }
    let user_level = user_level_findings(state_dir, root, home, in_use.as_ref(), &mut binaries)?;
    for (ok, text) in user_level
        .into_iter()
        .chain(grok_findings(home))
        .chain(state_split::finding(home))
    {
        note(ok, text);
    }
    let restart = running
        .as_ref()
        .map(|(_, pid)| restart_hint(home, state_dir, Some(*pid)));
    for (ok, text) in version_findings(
        running
            .as_ref()
            .map(|(version, _)| version.as_str())
            .zip(restart.as_deref()),
        &binaries,
    ) {
        note(ok, text);
    }
    first.append(&mut findings);
    if let Some(root) = root {
        first.extend(stale_copy::unregistered_findings(
            state_dir,
            coordinator_state.as_ref(),
            root,
        ));
    }
    Ok(first)
}

const MAX_REQUEST_ID_CHARS: usize = 128;

fn stale_request_id(kind: &str, id: &str, root: &str) -> String {
    use crate::ids::sha256::{digest, hex};
    let digest = digest(format!("{id}\0{root}").as_bytes());
    let episode = hex(digest.first_chunk::<4>().unwrap_or(&[0; 4]));
    let named = format!("{kind}-{id}-{episode}");
    if named.len() <= MAX_REQUEST_ID_CHARS {
        named
    } else {
        format!("{kind}-{episode}")
    }
}

fn version_of_the_running(
    state_dir: &std::path::Path,
    home: &UserHome,
) -> ((bool, String), Option<(String, u32)>) {
    let cli = crate::install::binary_version::VERSION;
    let answer = match ask(state_dir, "read".into(), Command::Version) {
        Ok(Outcome::Version { version, pid }) => {
            let restart = restart_hint(home, state_dir, Some(pid));
            let finding = coordinator_version(&version, pid, cli, &restart);
            return (finding, Some((version, pid)));
        }
        Ok(Outcome::Error { message, .. }) => message,
        Ok(other) => format!("unexpected answer {other:?}"),
        Err(error) => error.to_string(),
    };
    let restart = restart_hint(home, state_dir, None);
    let text = format!(
        "The coordinator does not report its version ({answer}), so it runs a build from before this one, {cli}; restart it: {restart}."
    );
    ((false, text), None)
}

/// The coordinator's version against this command's own: an older
/// coordinator keeps running the old build after an upgrade until it is
/// restarted, and nothing else says so.
fn coordinator_version(version: &str, pid: u32, cli: &str, restart: &str) -> (bool, String) {
    match crate::install::binary_version::order(version, cli) {
        Some(std::cmp::Ordering::Less) => (
            false,
            format!(
                "Coordinator version {version}, process {pid}, is older than this langspan, version {cli}: it still runs the build from before the upgrade. Restart it: {restart}."
            ),
        ),
        _ => (
            true,
            format!("Coordinator version {version}, process {pid}."),
        ),
    }
}

#[cfg(test)]
#[test]
fn a_coordinator_older_than_this_command_is_a_fix_with_its_restart() {
    let (ok, text) = coordinator_version("0.65.1", 10876, "0.67.0", "`restart`");
    assert!(!ok, "{text}");
    assert!(text.contains("0.65.1") && text.contains("0.67.0"), "{text}");
    assert!(text.ends_with("Restart it: `restart`."), "{text}");
    assert_eq!(
        coordinator_version("0.67.0", 1, "0.67.0", "`restart`"),
        (true, "Coordinator version 0.67.0, process 1.".to_owned())
    );
    assert!(coordinator_version("0.68.0", 1, "0.67.0", "`restart`").0);
}

#[cfg(test)]
#[test]
fn a_stale_request_id_follows_the_workspace_id_and_root_within_the_cap() {
    let first = stale_request_id("remove", "app", "/work/app");
    assert_eq!(first.len(), "remove-app-".len() + 8);
    assert_eq!(first, stale_request_id("remove", "app", "/work/app"));
    assert_ne!(first, stale_request_id("remove", "app", "/work/app-again"));
    assert_ne!(first, stale_request_id("remove", "other", "/work/app"));
    for length in [110, 112, 113, 114, 115, 128] {
        let id = "w".repeat(length);
        for kind in ["move", "remove"] {
            let request_id = stale_request_id(kind, &id, "/work/app");
            assert!(request_id.len() <= MAX_REQUEST_ID_CHARS, "{request_id}");
            assert!(request_id.starts_with(&format!("{kind}-")), "{request_id}");
        }
    }
}

/// Per-workspace coordinator status findings: directory existence, scan state,
/// index coverage and remote publication. Returns whether indexing is pending.
fn workspace_status_findings(
    state_dir: &std::path::Path,
    state: &langspan_core::State,
    shown: &[&langspan_core::Workspace],
    mut note: impl FnMut(bool, String),
) -> bool {
    let mut index_pending = false;
    for workspace in shown {
        let id = &workspace.workspace_id;
        if !std::path::Path::new(&workspace.root).is_dir() {
            let quoted = crate::install::quote(id);
            let move_id = crate::install::quote(&stale_request_id("move", id, &workspace.root));
            let request_id =
                crate::install::quote(&stale_request_id("remove", id, &workspace.root));
            note(
                false,
                format!(
                    "Workspace {id}: its root {:?} no longer exists, so the workspace is stale. If it moved or its volume is unmounted, run `langspan workspace move {quoted} NEW_ROOT --request-id {move_id}` or mount it. Otherwise remove it, which ends its sessions, notes and messages: `langspan workspace remove {quoted} --apply --request-id {request_id}`; if the reply says it was replayed, run it again with a new request ID.",
                    workspace.root
                ),
            );
            continue;
        }
        match state.scan_failures().get(id) {
            Some(failure) => note(
                false,
                format!(
                    "Workspace {id} at {:?}: the last scan failed ({}). File observations, check staleness and the index are as of the last scan that completed. Run `git -C {} status` to see Git's own error; if you no longer use that checkout, remove the workspace with `langspan workspace remove {} --apply`.",
                    workspace.root,
                    failure.detail,
                    crate::install::quote(&workspace.root),
                    crate::install::quote(id)
                ),
            ),
            None if state.workspace_git().contains_key(id) => match state.scan_coverage().get(id) {
                Some(coverage) => note(
                    true,
                    format!(
                        "Workspace {id}: scanned; repository and branch known. {}",
                        coverage_text(coverage)
                    ),
                ),
                None => note(
                    true,
                    format!(
                        "Workspace {id}: scanned; repository and branch known; every file versioned."
                    ),
                ),
            },
            None => note(
                false,
                format!(
                    "Workspace {id}: no scan has completed yet, so worktrees are not grouped and nothing is indexed."
                ),
            ),
        }
        if let Ok(Outcome::Graph { coverage, .. }) = ask(
            state_dir,
            "read".into(),
            Command::GraphSymbol {
                workspace_id: id.clone(),
                name: "_".into(),
                limit: 1,
                detail: false,
                blind_in_scope: true,
                rank: false,
                session_id: None,
                renamed: false,
            },
        ) {
            let behind = coverage.indexable_files - coverage.current_files;
            index_pending |= behind > 0 || coverage.scan_running || !coverage.scanned;
            note(
                behind == 0,
                format!(
                    "Workspace {id}: index holds {} of {} supported source files at their current content{}.",
                    coverage.current_files,
                    coverage.indexable_files,
                    if coverage.partial_files > 0 {
                        format!("; {} only partly parsed", coverage.partial_files)
                    } else {
                        String::new()
                    }
                ),
            );
            if coverage.blind_in_scope > 0 {
                note(
                    false,
                    format!(
                        "Workspace {id}: the index cannot read {} supported file(s) in full; `langspan graph blind-spots {id}` names them.",
                        coverage.blind_in_scope
                    ),
                );
            }
        }
        if let Some(link) = state.remote_links().get(id) {
            let heard = state
                .remote_peers()
                .values()
                .filter(|peer| &peer.workspace_id == id)
                .count();
            note(
                link.enabled || link.withdrawn,
                match (link.enabled, link.withdrawn) {
                    (true, _) => format!(
                        "Workspace {id}: publishing to {:?} at {} as {:?}; {} publication(s) recorded; {heard} teammate(s) heard.{}",
                        link.remote,
                        crate::git::remote::peer_ref(link),
                        link.name,
                        link.sequence,
                        if link.sequence == 0 {
                            " Nothing has been published yet: either there is no work to publish or the remote is not accepting it; see the coordinator's log."
                        } else {
                            ""
                        }
                    ),
                    (false, true) => {
                        format!("Workspace {id}: publication is off and its ref is removed.")
                    }
                    (false, false) => format!(
                        "Workspace {id}: publication is off but its ref {} has not yet been removed from {:?}. The coordinator keeps trying; if the host refuses deletions (see its log), delete the ref there by hand.",
                        crate::git::remote::peer_ref(link),
                        link.remote
                    ),
                },
            );
        }
    }
    index_pending
}

/// Print `doctor`'s findings, as text or `--json`, and its exit code: 1
/// when any needs attention.
fn report(findings: &[(bool, String)], json: bool) -> u8 {
    let problems = findings.iter().filter(|(ok, _)| !ok).count();
    if json {
        println!("{}", findings_json(findings));
    } else {
        for (ok, text) in findings {
            println!("{} {text}", if *ok { "ok" } else { "FIX" });
        }
        println!(
            "{}",
            if problems == 0 {
                "Nothing needs attention.".to_owned()
            } else {
                format!("{problems} thing(s) need attention.")
            }
        );
    }
    u8::from(problems > 0)
}

/// What `doctor` says about the size of the source index. Nothing when no
/// coordinator has made one here yet. Large means above 2 GiB, the budget in
/// ADR 0008; the index is derived, so the hint is to delete it.
fn source_index_finding(state_dir: &std::path::Path) -> Option<(bool, String)> {
    let path = state_dir.join("graph.sqlite3");
    if !path.is_file() {
        return None;
    }
    let bytes = ["", "-wal"]
        .iter()
        .map(|suffix| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            std::fs::metadata(name).map_or(0, |meta| meta.len())
        })
        .sum::<u64>();
    const BUDGET: u64 = 2 << 30;
    let size = format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0));
    Some(if bytes > BUDGET {
        (
            false,
            format!(
                "Source index: {size} on disk, above the advisory {} GiB budget. Indexing continues. The coordinator forgets removed workspaces and checks for free space to compact daily. To reclaim the space now, stop the coordinator and delete {}. It is rebuilt from the working trees.",
                BUDGET >> 30,
                path.display()
            ),
        )
    } else {
        (true, format!("Source index: {size} on disk."))
    })
}

/// What `doctor` reads from the files of the state directory itself.
fn state_dir_findings(
    state_dir: &std::path::Path,
    deadline: Option<std::time::Instant>,
) -> impl Iterator<Item = (bool, String)> {
    [
        event_log_finding(state_dir, deadline),
        store_writers_finding(state_dir),
        source_index_finding(state_dir),
        removed_settings_finding(state_dir),
    ]
    .into_iter()
    .flatten()
}

/// Says which keys of `config.json` belong to removed features: this build
/// reads past them, so what they once turned on is off.
fn removed_settings_finding(state_dir: &std::path::Path) -> Option<(bool, String)> {
    let bytes = crate::fs::local::read_private(&state_dir.join("config.json"), 8192).ok()??;
    let config: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes).ok()?;
    let mut removed = crate::fs::local::REMOVED_SETTINGS.to_vec();
    removed.retain(|key| config.contains_key(*key));
    (!removed.is_empty()).then(|| {
        let shown = state_dir.join("config.json");
        let text = format!(
            "{} still has `{}`, for a removed feature. It does nothing now; delete it.",
            shown.display(),
            removed.join("` and `")
        );
        (true, text)
    })
}

#[cfg(test)]
#[test]
fn a_setting_of_a_removed_feature_is_named_and_a_current_one_is_not() {
    let state = std::env::temp_dir().join(format!("ls-doctor-removed-{}", std::process::id()));
    let finding = |text: &str| {
        crate::fs::local::replace_private(&state, "config.json", text.as_bytes()).unwrap();
        removed_settings_finding(&state)
    };
    assert_eq!(finding(r#"{"owner_grants":false}"#), None);
    for key in crate::fs::local::REMOVED_SETTINGS {
        let (ok, text) = finding(&format!(r#"{{"{key}":1}}"#)).unwrap();
        assert!(ok && text.contains(&format!("still has `{key}`")), "{text}");
    }
    std::fs::remove_dir_all(state).unwrap();
}

/// What `doctor` says about the store's writer versions and compatibility floor, read-only.
fn store_writers_finding(state_dir: &std::path::Path) -> Option<(bool, String)> {
    let path = state_dir.join("state.sqlite3");
    if !path.is_file() {
        return None;
    }
    match crate::store::inspect_store_writers(&path).ok()?? {
        crate::store::StoreWriters::Compatible {
            oldest: Some(oldest),
            newest,
        } => Some((
            true,
            format!("Store writers: oldest {oldest}, newest {newest}."),
        )),
        crate::store::StoreWriters::Compatible {
            oldest: None,
            newest,
        } => Some((
            true,
            format!("Store writers: oldest not recorded, newest {newest}."),
        )),
        crate::store::StoreWriters::Unsupported(reason) => {
            Some((false, format!("Store writers: {reason}")))
        }
    }
}

/// What `doctor` says about the event log's hash chain (roadmap J9): its
/// head digest, for a person to write down elsewhere, or the first event
/// that no longer checks. Read from the store file, beside the coordinator
/// or without it. Nothing when no coordinator has made a store here yet.
fn event_log_finding(
    state_dir: &std::path::Path,
    deadline: Option<std::time::Instant>,
) -> Option<(bool, String)> {
    let path = state_dir.join("state.sqlite3");
    if !path.is_file() {
        return None;
    }
    let verification = match deadline {
        Some(deadline) => crate::store::chain::verify_until(&path, deadline),
        None => crate::store::chain::verify(&path).map(Some),
    };
    Some(match verification {
        Ok(None) => (
            true,
            "Event log: source indexing is incomplete and chain verification exceeded doctor's time limit. Run `langspan events verify` to check the full chain and see its head digest.".into(),
        ),
        Ok(Some(verdict)) => match &verdict.head {
            Some(head) if verdict.unchained > 0 => (
                true,
                format!(
                    "Event log: {} events chained, head {head}; the coordinator is chaining {} newer events in the background. Run `langspan events verify` once it finishes to see the full chain's head digest.",
                    verdict.events, verdict.unchained
                ),
            ),
            Some(head) => (
                true,
                format!(
                    "Event log: {} events chained, head {head}. LangSpan sends this digest nowhere; write it down to check the log against later with `langspan events verify`.",
                    verdict.events
                ),
            ),
            None => (
                false,
                format!(
                    "Event log: {}. The log changed after it was written; `langspan events verify` checks it again. The coordinator keeps running: the chain shows a change, it does not prevent one.",
                    verdict.text()
                ),
            ),
        },
        Err(error) => (
            false,
            format!("Event log: its chain could not be checked: {error}"),
        ),
    })
}

#[cfg(test)]
#[test]
fn an_event_log_check_past_its_deadline_stops_reading_and_is_informational() {
    let dir = std::env::temp_dir().join(format!("ls-doctor-chain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("state.sqlite3");
    drop(crate::store::Store::open(&path).unwrap());
    let mut db = rusqlite::Connection::open(&path).unwrap();
    let tx = db.transaction().unwrap();
    let latest = "SELECT digest FROM events ORDER BY seq DESC LIMIT 1";
    let mut head: String = tx.query_row(latest, [], |row| row.get(0)).unwrap();
    for n in 0..600 {
        let event = format!("{{\"n\":{n}}}");
        head = crate::store::chain::link(&head, &event);
        let digest = if n == 500 { "broken" } else { &head };
        tx.execute(
            "INSERT INTO events(event_json, digest) VALUES (?1, ?2)",
            [&event, digest],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    drop(db);
    let (ok, text) = event_log_finding(&dir, None).unwrap();
    assert!(!ok && text.contains("broken at event"), "{text}");
    let (ok, text) = event_log_finding(&dir, Some(std::time::Instant::now())).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "{text}");
    assert!(
        text.contains("chain verification exceeded doctor's time limit"),
        "{text}"
    );
}

/// What `doctor` says about each linked worktree of `root`'s repository with
/// a LangSpan install of its own that the host may not run there
/// (`Vendor::worktree_hooks`, ADR 0003).
fn worktree_install_findings(
    state_dir: &std::path::Path,
    root: &std::path::Path,
) -> Vec<(bool, String)> {
    use crate::{
        hook::install_at,
        install::{Vendor, WorktreeHooks},
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let listed = match crate::git::output(
        root,
        &["worktree", "list", "--porcelain", "-z"],
        deadline,
        1 << 20,
    ) {
        Ok(listed) => listed,
        Err(error) => {
            return vec![(
                true,
                format!(
                    "Linked worktrees of {} were not checked: {error}.",
                    root.display()
                ),
            )];
        }
    };
    let mut trees = listed
        .split(|byte| *byte == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
        .filter_map(|path| std::fs::canonicalize(String::from_utf8_lossy(path).as_ref()).ok());
    let Some(main) = trees.next() else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    for tree in trees {
        for vendor in Vendor::ALL {
            let Some((file, own)) = install_at(vendor, state_dir, &tree) else {
                continue;
            };
            let name = vendor.name();
            match vendor.worktree_hooks() {
                WorktreeHooks::Both => {}
                WorktreeHooks::MainOnly => {
                    let fix = format!(
                        "run `langspan hooks install {name} --workspace ID --root {} --apply`",
                        main.display()
                    );
                    let coverage = match install_at(vendor, state_dir, &main) {
                        None => Err(format!("Nothing coordinates it: {fix}.")),
                        Some((main_file, registration)) => {
                            match main_install_problem(vendor, &main_file, &registration) {
                                Some(problem) => Err(format!(
                                    "Nothing coordinates it: the main checkout's hook in {} {problem}; {fix} again.",
                                    main_file.display()
                                )),
                                None => Ok(format!(
                                    "The main checkout's hook coordinates it as workspace {}.",
                                    own.workspace_id
                                )),
                            }
                        }
                    };
                    findings.push((
                        coverage.is_ok(),
                        format!(
                            "{name}: a session started in linked worktree {} does not run the hooks installed in {} (observed on {}); it runs the main checkout's project hooks. {}",
                            tree.display(),
                            file.display(),
                            vendor.worktree_hooks_observed().unwrap_or("this host"),
                            coverage.unwrap_or_else(|problem| problem)
                        ),
                    ));
                }
                WorktreeHooks::Unconfirmed => findings.push((
                    true,
                    format!(
                        "{name}: whether a session started in linked worktree {} runs the hooks installed in {} has not been observed on a real host. The main checkout's hook, where the host runs it there, also decides, as workspace {}, so it does not step aside.",
                        tree.display(),
                        file.display(),
                        own.workspace_id
                    ),
                )),
            }
        }
    }
    findings
}

/// Why the main checkout's hook in `file`, with `registration`, cannot run
/// for a linked worktree, if it cannot: its executable is gone or it lacks
/// an event the host sends. Checked as `doctor` checks the root it is given,
/// since for a host that runs only the main checkout's hooks it is the one
/// hook a worktree session has.
fn main_install_problem(
    vendor: crate::install::Vendor,
    file: &std::path::Path,
    registration: &crate::install::Registration,
) -> Option<String> {
    use crate::install;
    let mut problems = Vec::new();
    if !registration.executable.is_file() {
        problems.push("cannot start: its executable no longer exists".to_owned());
    }
    match install::read(file) {
        Ok(Some(settings)) => {
            let missing = install::missing_events(vendor, &settings, |hook| {
                install::is_managed_for(vendor, hook)
            });
            if !missing.is_empty() {
                problems.push(format!("is not installed for {}", missing.join(", ")));
            }
            let stale = install::stale_matchers(vendor, &settings, |hook| {
                install::is_managed_for(vendor, hook)
            });
            if !stale.is_empty() {
                problems.push(format!("has, for {}, {STALE_MATCHER}", stale.join(", ")));
            }
        }
        Ok(None) => problems.push("could not be read".to_owned()),
        Err(error) => problems.push(format!("could not be read: {error}")),
    }
    (!problems.is_empty()).then(|| problems.join(" and "))
}

/// What `doctor` says of the tool events whose installed matcher is not the
/// one this version writes (`install::stale_matchers`).
const STALE_MATCHER: &str = "the matcher does not name the tools this version handles";

/// Whether `state_dir`'s socket accepts a connection within a second.
#[cfg(unix)]
fn accepts_connections(state_dir: &std::path::Path) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    client::accepts(state_dir, deadline)
}
#[cfg(not(unix))]
fn accepts_connections(_: &std::path::Path) -> bool {
    false
}

/// How to restart the coordinator for `state_dir`: through the login
/// service when `setup` installed one, otherwise by stopping process `pid`
/// (when known) and starting it again. Never run by `doctor` itself.
fn restart_hint(home: &UserHome, state_dir: &std::path::Path, pid: Option<u32>) -> String {
    let then = "do it between agents' turns: a restart ends the leases they hold, and each session is coordinated again when it next acts";
    if let Some(command) = crate::install::service::restart_command(home, state_dir) {
        return format!("{command} ({then})");
    }
    format!(
        "stop it ({}) and start it with `langspan daemon --state-dir {}` ({then})",
        match pid {
            Some(pid) => format!("`kill {pid}`"),
            None => "the `langspan daemon` process".to_owned(),
        },
        state_dir.display()
    )
}

/// What `doctor` says of each executable in `binaries` (what names it, and
/// its path), against the coordinator's version and how to restart it in
/// `running`, when it says. The version is read from the file
/// (`binary_version::of_file`), never by running it: a project's
/// configuration names it. One finding per executable, naming everything
/// that runs it.
fn version_findings(
    running: Option<(&str, &str)>,
    binaries: &[(String, PathBuf)],
) -> Vec<(bool, String)> {
    use crate::install::binary_version;
    use std::cmp::Ordering;
    let mut grouped: Vec<(Vec<&str>, &std::path::Path)> = Vec::new();
    for (label, path) in binaries {
        match grouped.iter_mut().find(|(_, seen)| *seen == path.as_path()) {
            Some((labels, _)) if labels.contains(&label.as_str()) => {}
            Some((labels, _)) => labels.push(label),
            None => grouped.push((vec![label], path)),
        }
    }
    let mut findings = Vec::new();
    for (labels, path) in grouped {
        let labels = labels.join(", ");
        let path_text = path.display();
        let version = match binary_version::of_file(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                findings.push((
                    false,
                    format!("{labels}: {path_text} could not be read for its version: {error}."),
                ));
                continue;
            }
            Ok(version) => version,
        };
        let finding = match (version, running) {
            (None, None) => (
                true,
                format!(
                    "{labels}: {path_text} does not record its version: a LangSpan build from before versions were recorded, or not LangSpan."
                ),
            ),
            (None, Some((coordinator, _))) => (
                false,
                format!(
                    "{labels}: {path_text} does not record its version, so it is a LangSpan build from before versions were recorded, or not LangSpan; the coordinator runs version {coordinator}. Upgrade the binary at that path, or install these again from the coordinator's."
                ),
            ),
            (Some(version), None) => (true, format!("{labels}: {path_text}, version {version}.")),
            (Some(version), Some((coordinator, _))) if version == coordinator => (
                true,
                format!("{labels}: {path_text}, version {version}, as the coordinator's."),
            ),
            (Some(version), Some((coordinator, restart))) => (
                false,
                match binary_version::order(coordinator, &version) {
                    Some(Ordering::Less) => format!(
                        "{labels}: {path_text}, version {version}; the coordinator, version {coordinator}, is older than this binary; restart it: {restart}."
                    ),
                    Some(Ordering::Greater) => format!(
                        "{labels}: {path_text}, version {version}; the coordinator, version {coordinator}, is newer than this binary. Upgrade the binary at that path, or install these again from the coordinator's."
                    ),
                    _ => format!(
                        "{labels}: {path_text}, version {version}; the coordinator runs version {coordinator}. Run one version: upgrade the binary at that path, then restart the coordinator: {restart}."
                    ),
                },
            ),
        };
        findings.push(finding);
    }
    findings
}

fn grok_findings(home: &UserHome) -> Vec<(bool, String)> {
    use crate::install::{self, Vendor, grok};
    let Some(dir) = grok::home(&home.home, home.env_path("GROK_HOME")) else {
        return Vec::new();
    };
    let path = grok::hooks_path(&dir);
    let location = path.display();
    let native = match install::read(&path) {
        Ok(Some(settings)) if grok::complete(&settings, grok::managed) => {
            (true, format!("grok: LangSpan's hooks are in {location}"))
        }
        Ok(_) => (
            false,
            format!(
                "grok: LangSpan's hooks are missing or out of date in {location}; run langspan install --apply"
            ),
        ),
        Err(error) => (false, format!("grok: {error}")),
    };
    std::iter::once(native)
        .chain(
            grok::import_finding(
                &home.files(Vendor::ClaudeCode).hooks,
                &dir,
                home.env_value("GROK_CLAUDE_HOOKS_ENABLED").as_deref(),
            )
            .map(|(off, text)| {
                (
                    true,
                    if off {
                        text
                    } else {
                        format!("warning: {text}")
                    },
                )
            }),
        )
        .collect()
}

fn user_skill_findings(
    vendor: crate::install::Vendor,
    files: &crate::install::user_install::HostFiles,
    findings: &mut Vec<(bool, String)>,
) {
    let name = vendor.name();
    if crate::cli::skill::USER_HOSTS.contains(&vendor) {
        let path = crate::cli::skill::path(vendor, &files.config_dir);
        findings.push(skill_finding(
            vendor,
            &path,
            &format!("langspan install --skill --hosts {name} --apply"),
        ));
        if vendor == crate::install::Vendor::Codex
            && let Some(problem) = crate::cli::skill::codex_unread(&files.config_dir)
        {
            findings.push((false, format!("{name}: {problem}.")));
        }
    }
    if vendor == crate::install::Vendor::ClaudeCode
        && let Ok(Some(plan)) = crate::cli::task_skills::plan_retired(&files.config_dir)
    {
        findings.push((
            false,
            format!(
                "{name}: the skill in {} names commands that are gone; run `langspan install --hosts {name} --apply` to remove it.",
                plan.path.display()
            ),
        ));
    }
}

fn default_state_dir_finding(
    vendor: crate::install::Vendor,
    files: &crate::install::user_install::HostFiles,
) -> Option<(bool, String)> {
    let name = vendor.name();
    crate::install::user_install::detect::names_default_state_dir(vendor, files).then(|| {
        (
            false,
            format!(
                "{name}: LangSpan's user-level entries name the default state directory, so they ignore LANGSPAN_STATE_DIR; run `langspan install --hosts {name} --apply` again."
            ),
        )
    })
}

fn user_level_findings(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    home: &UserHome,
    in_use: Option<&InUse>,
    binaries: &mut Vec<(String, PathBuf)>,
) -> Result<Vec<(bool, String)>, crate::Error> {
    use crate::{install, install::Vendor, install::user_install};
    let mut findings = Vec::from_iter(crate::hook::unknown_tool::finding(state_dir));
    let check = |executable: &std::path::Path, dir: &std::path::Path| -> String {
        let mut problems = String::new();
        if !executable.is_file() {
            problems.push_str("; its executable no longer exists, so it does nothing: run `langspan install --apply` again");
        }
        if !install::same_directory(dir, state_dir) {
            problems.push_str("; it uses a different state directory than this command, so it talks to a different coordinator");
        }
        problems
    };
    for vendor in Vendor::ALL {
        let name = vendor.name();
        let files = home.files(vendor);
        let native = match user_install::detect::native_present(vendor, home) {
            Ok(found) => found,
            Err(error) => {
                findings.push((false, format!("{name}: {error}")));
                false
            }
        };
        // With shared Google settings, only LangSpan's own hook or MCP
        // entry identifies Antigravity in the absence of native markers.
        if !native && vendor != Vendor::Antigravity {
            continue;
        }
        let before = findings.len();
        let (hooks, missing, stale): (Vec<install::UserRegistration>, Vec<&str>, Vec<&str>) =
            match install::read(&files.hooks) {
                Err(error) => {
                    findings.push((false, format!("{}: {error}", files.hooks.display())));
                    (Vec::new(), Vec::new(), Vec::new())
                }
                Ok(None) => (Vec::new(), Vec::new(), Vec::new()),
                Ok(Some(settings)) => {
                    let ours =
                        |hook: &serde_json::Value| install::is_user_managed_for(vendor, hook);
                    if vendor == Vendor::Codex
                        && let Some(problem) =
                            codex_trust::problem(&files.hooks, &files.mcp, root, &settings, ours)
                    {
                        findings.push((false, problem));
                    }
                    let problems = settings_problems(vendor, &files.hooks, &settings);
                    findings.extend(problems.map(|problem| (false, problem)));
                    (
                        install::managed_hooks(&settings, ours)
                            .iter()
                            .filter_map(|hook| install::parse_user_hook(vendor, hook))
                            .collect(),
                        install::missing_events(vendor, &settings, ours),
                        install::stale_matchers(vendor, &settings, ours),
                    )
                }
            };
        let server: Result<Option<user_install::McpServer>, String> = match vendor {
            Vendor::ClaudeCode | Vendor::Antigravity => match install::read_mcp(vendor, &files.mcp) {
                Err(error) => Err(error.to_string()),
                Ok(config) => match config
                    .as_ref()
                    .and_then(|config| config.get("mcpServers"))
                    .and_then(|servers| servers.get(user_install::SERVER_NAME))
                {
                    None => Ok(None),
                    Some(entry) => user_install::parse_claude_entry(entry).map(Some).ok_or_else(|| {
                        "an MCP server named `langspan` is registered but LangSpan did not write it".into()
                    }),
                },
            },
            Vendor::Codex => install::read_text(&files.mcp)
                .map_err(|e| e.to_string())
                .and_then(|text| user_install::parse_codex(text.as_deref().unwrap_or(""))),
        };
        let server = match server {
            Ok(server) => server,
            Err(error) => {
                findings.push((false, format!("{}: {error}", files.mcp.display())));
                None
            }
        };
        if !native && hooks.is_empty() && server.is_none() {
            continue;
        }
        let readable = findings.len() == before;
        user_skill_findings(vendor, &files, &mut findings);
        if hooks.is_empty() && server.is_none() {
            let uncovered = in_use.filter(|in_use| {
                in_use.hosts.iter().any(|host| host != name)
                    && readable
                    && user_install::detect::lacks_project_install(vendor, &in_use.roots, state_dir)
            });
            findings.push((
                uncovered.is_none(),
                format!(
                    "{name}: no user-level install under {}; repositories need a project install, or run `{}`.{}",
                    home.home.display(),
                    crate::install::user_install::detect::install_command(vendor, home, state_dir),
                    if uncovered.is_some() {
                        " Sessions of another host use this coordinator and no registered workspace has a project install for this one, so its edits are not coordinated."
                    } else {
                        ""
                    }
                ),
            ));
            continue;
        }
        for hook in &hooks {
            if install::same_directory(&hook.state_dir, state_dir) {
                binaries.push((
                    format!("User-level hooks ({name})"),
                    hook.executable.clone(),
                ));
            }
        }
        if let Some(server) = &server
            && install::same_directory(&server.state_dir, state_dir)
        {
            binaries.push((
                format!("User-level MCP server ({name})"),
                server.executable.clone(),
            ));
        }
        findings.extend(default_state_dir_finding(vendor, &files));
        match hooks.first() {
            Some(first) => {
                let mut problems = String::new();
                if !missing.is_empty() {
                    problems.push_str(&format!(
                        "; not for {}, which an install from an earlier version leaves out: run `langspan install --hosts {name} --apply` again",
                        missing.join(", ")
                    ));
                }
                if !stale.is_empty() {
                    problems.push_str(&format!(
                        "; {}: {STALE_MATCHER}, so tools LangSpan handles are not coordinated: run `langspan install --hosts {name} --apply` again",
                        stale.join(", ")
                    ));
                }
                for hook in &hooks {
                    let problem = check(&hook.executable, &hook.state_dir);
                    if !problems.contains(&problem) {
                        problems.push_str(&problem);
                    }
                }
                findings.push((
                    problems.is_empty(),
                    format!(
                        "{name}: user-level hooks installed in {} for {} event(s), state directory {}{problems}.",
                        files.hooks.display(),
                        hooks.len(),
                        first.state_dir.display(),
                    ),
                ));
            }
            None => findings.push((
                false,
                format!(
                    "{name}: the MCP server is registered but the user-level hooks are not installed in {}; run `langspan install --hosts {name} --apply`.",
                    files.hooks.display()
                ),
            )),
        }
        match server {
            Some(server) => {
                let problems = check(&server.executable, &server.state_dir);
                findings.push((
                    problems.is_empty(),
                    format!(
                        "{name}: MCP server `langspan` registered in {}, state directory {}{problems}.",
                        files.mcp.display(),
                        server.state_dir.display()
                    ),
                ));
            }
            None => findings.push((
                false,
                format!(
                    "{name}: user-level hooks are installed but the MCP server is not registered in {}; run `langspan install --hosts {name} --apply`.",
                    files.mcp.display()
                ),
            )),
        }
    }
    Ok(findings)
}

fn project_hook_findings(
    vendor: crate::install::Vendor,
    settings: &serde_json::Value,
    path: &std::path::Path,
    root: &std::path::Path,
    home: &UserHome,
) -> Vec<String> {
    use crate::install::{self, Vendor};
    let mut findings = Vec::new();
    if vendor == Vendor::Codex {
        findings.extend(codex_trust::problem(
            path,
            &home.files(vendor).mcp,
            Some(root),
            settings,
            |hook| install::is_managed_for(vendor, hook),
        ));
    }
    findings.extend(settings_problems(vendor, path, settings));
    findings
}

/// What `doctor` says when the host is told not to run LangSpan's hooks in
/// the file at `path` at all, or when they have options no install of this
/// version writes, which the hook ignores.
fn settings_problems(
    vendor: crate::install::Vendor,
    path: &std::path::Path,
    settings: &serde_json::Value,
) -> impl Iterator<Item = String> {
    use crate::install;
    let (name, path) = (vendor.name(), path.display());
    let off = install::switched_off(vendor, settings).then(|| format!(
        "{name}: the `{}` hook definition in {path} has \"enabled\": false, so none of LangSpan's hooks there run; remove that line or set it to true.",
        vendor.installed_table(settings),
    ));
    let unwritten = install::unwritten_option(settings, |hook| {
        install::is_managed_for(vendor, hook) || install::is_user_managed_for(vendor, hook)
    })
    .map(|option| format!("{name}: LangSpan's hooks in {path} have {option}, which this version does not write: run the install again."));
    off.into_iter().chain(unwritten)
}

/// What `doctor` says about the LangSpan skill in the file at `path`. Not
/// installing it is a choice (it is off by default), not a problem.
fn skill_finding(
    vendor: crate::install::Vendor,
    path: &std::path::Path,
    install: &str,
) -> (bool, String) {
    use crate::cli::skill::{State, file_state};
    let name = vendor.name();
    match file_state(vendor, path) {
        Ok(State::Absent) => (
            true,
            format!(
                "{name}: the LangSpan skill is not installed in {} (optional; `{install}` writes it).",
                path.display()
            ),
        ),
        Ok(State::Current) => (
            true,
            format!(
                "{name}: the LangSpan skill is installed and up to date in {}.",
                path.display()
            ),
        ),
        Ok(State::Outdated) => (
            false,
            format!(
                "{name}: the LangSpan skill in {} differs from this version's; run `{install}` to replace it.",
                path.display()
            ),
        ),
        Ok(State::Unmanaged) => (
            true,
            format!(
                "{name}: {} is a symlink or not a regular file, so the LangSpan skill is not installed there; LangSpan leaves it alone and will not write its skill through it.",
                path.display()
            ),
        ),
        Err(error) => (false, error),
    }
}
