//! `langspan doctor`: what would explain why nothing is being coordinated.

use super::ask;
use crate::cli::codex_hooks as codex_trust;
use crate::install::user_install::detect::UserHome;
use crate::ipc::client;
use crate::person::diagnostics::findings_json;
use in_use::InUse;
use langspan_core::{Command, Outcome};
use std::path::PathBuf;

mod in_use;
mod others;
mod stale_copy;
mod state_split;

/// What doctor reads whole beside the short view of who is at work.
const ALL_OF: [&str; 4] = ["workspace", "scan_failure", "scan_coverage", "adoption"];

/// Each fault that keeps this checkout from being coordinated, with the
/// command that fixes it. Exit 0 only when nothing needs attention.
pub fn doctor(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    home: &UserHome,
    json: bool,
) -> Result<u8, crate::Error> {
    let findings = findings(state_dir, root, home, CHAIN_TIME)?;
    Ok(report(&findings, json))
}

fn status_timeout() -> std::time::Duration {
    let real = std::time::Duration::from_secs(6);
    crate::text::test_setting::at_most("LANGSPAN_TEST_CALL_MS", real)
}

fn status_failure(state_dir: &std::path::Path, error: crate::ipc::client::ClientError) -> String {
    let directory = state_dir.display();
    match error {
        crate::ipc::client::ClientError::Refused(detail)
            if detail.starts_with(langspan_core::ErrorCode::CoordinationUnavailable.as_str()) =>
        {
            format!(
                "Coordinator at {directory} reports {detail}. Run `langspan doctor` again to check whether the queue has drained. A restart ends active leases."
            )
        }
        error if accepts_connections(state_dir) => format!(
            "Coordinator at {directory} accepts connections but does not answer: {error}. It is running but stuck; restart it: {}.",
            restart_hint(None)
        ),
        error if matches!(crate::ipc::client::running(state_dir), Ok(true)) => {
            format!("Coordinator not ready at {directory}: {error}.")
        }
        error => format!(
            "Coordinator not reachable at {directory}: {error}. A hook starts one when it finds none, unless LANGSPAN_AUTOSTART=off; `langspan daemon` starts one here."
        ),
    }
}

const CHAIN_TIME: std::time::Duration = std::time::Duration::from_secs(1);

/// What `doctor` found, each as whether it is only a note and what it says:
/// the workspace of `root` or of the current folder first. Reads only (ADR
/// 0025).
pub fn findings(
    state_dir: &std::path::Path,
    root: Option<&std::path::Path>,
    home: &UserHome,
    chain_time: std::time::Duration,
) -> Result<Vec<(bool, String)>, crate::Error> {
    let mut first: Vec<(bool, String)> = Vec::new();
    let mut findings: Vec<(bool, String)> = Vec::new();
    let mut note = |ok: bool, text: String| findings.push((ok, text));
    let mut in_use: Option<InUse> = None;
    let mut running: Option<(String, u32)> = None;
    let mut binaries: Vec<(String, PathBuf)> = Vec::new();
    let coordinator_state = match state_for_doctor(state_dir) {
        Err(error) => {
            note(false, status_failure(state_dir, error));
            None
        }
        Ok(state) => {
            in_use = Some(InUse::new(&state));
            let (old, answered) = version_of_the_running(state_dir);
            old.into_iter().for_each(|text| note(false, text));
            running = answered;
            let shown = others::shown(&state, root);
            first.extend(scan_findings(state_dir, &state, &shown));
            first.extend(stale_copy::workspace_findings(state_dir, &state, &shown));
            first.extend(others::perhaps_renamed(&state, &shown, root));
            Some(state)
        }
    };
    let chain = event_log_finding(state_dir, std::time::Instant::now() + chain_time);
    let files = [
        chain,
        store_writers_finding(state_dir),
        source_index_finding(state_dir),
    ];
    for (ok, text) in files.into_iter().flatten() {
        note(ok, text);
    }
    if let Some(root) = root {
        use crate::install::{self, Vendor};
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
            let name = vendor.name();
            let again = format!(
                "run `langspan hooks install {name} --workspace ID --root {} --apply` again",
                root.display()
            );
            for problem in hook_problems(&missing, &stale, exists, points_here, &again) {
                note(
                    false,
                    format!("{name} hooks in {}: {problem}.", root.display()),
                );
            }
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
                    Ok(Some(Some(server))) => {
                        let here = install::same_directory(&server.state_dir, state_dir);
                        for problem in
                            hook_problems(&[], &[], server.executable.is_file(), here, &again)
                        {
                            note(
                                false,
                                format!("{name}: MCP server in {}: {problem}.", mcp.display()),
                            );
                        }
                        if here {
                            binaries.push((
                                format!("MCP server ({name}) in {}", mcp.display()),
                                server.executable,
                            ));
                        }
                    }
                }
                let install = format!(
                    "langspan hooks install {name} --workspace ID --root {} --apply",
                    root.display()
                );
                let path = crate::cli::skill::project_path(vendor, root);
                if let Some(text) = skill_finding(vendor, &path, &install) {
                    note(false, text);
                }
            }
        }
        for text in worktree_install_findings(state_dir, root) {
            note(false, text);
        }
    }
    if std::env::var_os("GROK_HOOK_EVENT").is_some_and(|event| !event.is_empty()) {
        note(false, "GROK_HOOK_EVENT is set. Unset it before starting Claude Code so LangSpan's hooks can run.".into());
    }
    let user_level = user_level_findings(state_dir, root, home, in_use.as_ref(), &mut binaries)?;
    for (ok, text) in user_level
        .into_iter()
        .chain(grok_finding(home))
        .chain(state_split::finding(home))
    {
        note(ok, text);
    }
    let restart = running.as_ref().map(|(_, pid)| restart_hint(Some(*pid)));
    if let Some(((version, _), restart)) = running.as_ref().zip(restart.as_deref()) {
        for text in version_findings((version, restart), &binaries) {
            note(false, text);
        }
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

/// Why hooks or an MCP server found in a configuration do not coordinate.
fn hook_problems(
    missing: &[&str],
    stale: &[&str],
    exists: bool,
    points_here: bool,
    again: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    if !missing.is_empty() {
        let missing = missing.join(", ");
        problems.push(format!("not installed for {missing}: {again}"));
    }
    if !stale.is_empty() {
        let stale = stale.join(", ");
        problems.push(format!("{stale}: {STALE_MATCHER}: {again}"));
    }
    if !exists {
        problems.push(format!("the executable no longer exists: {again}"));
    }
    if !points_here {
        problems.push("a different state directory than this command's, so a different coordinator: name that one with `--state-dir`, or install again".into());
    }
    problems
}

fn version_of_the_running(state_dir: &std::path::Path) -> (Option<String>, Option<(String, u32)>) {
    let cli = crate::install::binary_version::VERSION;
    let answer = match ask(state_dir, "read".into(), Command::Version) {
        Ok(Outcome::Version { version, pid }) => {
            let restart = restart_hint(Some(pid));
            let mut finding = coordinator_version(&version, pid, cli, &restart);
            if crate::process::is_throttled(pid) {
                finding
                    .get_or_insert_with(|| format!("Coordinator version {version}, process {pid}."))
                    .push_str(" It runs at background priority, a limit of the program that started it, so every agent waits longer. Stop it; a hook from a normal terminal then starts one without the limit.");
            }
            return (finding, Some((version, pid)));
        }
        Ok(Outcome::Error { message, .. }) => message,
        Ok(other) => format!("unexpected answer {other:?}"),
        Err(error) => error.to_string(),
    };
    let restart = restart_hint(None);
    let text = format!(
        "The coordinator does not report its version ({answer}), so it runs a build from before this one, {cli}; restart it: {restart}."
    );
    (Some(text), None)
}

/// The coordinator's version against this command's own: an older
/// coordinator keeps running the old build after an upgrade until it is
/// restarted, and nothing else says so.
fn coordinator_version(version: &str, pid: u32, cli: &str, restart: &str) -> Option<String> {
    let order = crate::install::binary_version::order(version, cli);
    (order == Some(std::cmp::Ordering::Less)).then(|| format!(
        "Coordinator version {version}, process {pid}, is older than this langspan, version {cli}: it still runs the build from before the upgrade. Restart it: {restart}."
    ))
}

#[cfg(test)]
#[test]
fn a_coordinator_older_than_this_command_is_a_fix_with_its_restart() {
    let text = coordinator_version("0.65.1", 10876, "0.67.0", "`restart`").unwrap();
    assert!(text.contains("0.65.1") && text.contains("0.67.0"), "{text}");
    assert!(text.ends_with("Restart it: `restart`."), "{text}");
    assert_eq!(
        coordinator_version("0.67.0", 1, "0.67.0", "`restart`"),
        None
    );
    assert_eq!(
        coordinator_version("0.68.0", 1, "0.67.0", "`restart`"),
        None
    );
}

fn scan_findings(
    state_dir: &std::path::Path,
    state: &langspan_core::State,
    shown: &[&langspan_core::Workspace],
) -> Vec<(bool, String)> {
    let failed = |workspace: &&langspan_core::Workspace| {
        let id = &workspace.workspace_id;
        let failure = state.scan_failures().get(id)?;
        Some((
            false,
            format!(
                "Workspace {id} at {:?}: the last scan failed ({}). What LangSpan knows of its files is from the last scan that completed. Run `git -C {} status` to see Git's own error; if you no longer use that checkout, remove the workspace with `langspan workspace remove {} --apply`.",
                workspace.root,
                failure.detail,
                crate::install::quote(&workspace.root),
                crate::install::quote(id)
            ),
        ))
    };
    let mut findings = Vec::from_iter(shown.iter().filter_map(failed));
    for workspace in shown {
        findings.extend(index_findings(state_dir, state, &workspace.workspace_id));
    }
    findings
}

fn index_findings(
    state_dir: &std::path::Path,
    state: &langspan_core::State,
    id: &str,
) -> Vec<(bool, String)> {
    let mut findings = Vec::new();
    if let Some(coverage) = state.scan_coverage().get(id).filter(|one| one.is_partial()) {
        let count = coverage.omitted + coverage.too_large + coverage.unreadable;
        let named = coverage
            .too_large_paths
            .iter()
            .chain(&coverage.unreadable_paths);
        let named: Vec<String> = named.take(3).map(|path| format!("{path:?}")).collect();
        let text = format!(
            "Workspace {id}: {count} file(s) are not versioned (over 4 MiB, not readable, or not reached yet)"
        );
        findings.push((
            true,
            [text, named.join(", ")].join(if named.is_empty() { "" } else { ": " }),
        ));
    }
    if state.scan_failures().contains_key(id) {
        return findings;
    }
    let question = Command::GraphReferences {
        workspace_id: id.to_owned(),
        name: "_".into(),
        limit: 1,
    };
    if let Ok(Outcome::Graph { coverage, .. }) = ask(state_dir, "read".into(), question)
        && let Some(fault) = index_fault(&coverage, works_there_since(state, id, scan_wait()))
    {
        findings.push((false, format!(
            "Workspace {id}: {fault}. If that stays, restart the coordinator: {}. Its log is {}.",
            restart_hint(None),
            state_dir.join("daemon.log").display()
        )));
    }
    findings
}

/// `at_work`: a session has been there long enough for the index to be ready.
fn index_fault(coverage: &langspan_core::GraphCoverage, at_work: bool) -> Option<String> {
    let (current, all) = (coverage.current_files, coverage.indexable_files);
    if coverage.scan_running || !coverage.scanned {
        at_work.then(|| {
            "a session works there, but no scan has reached the source index, so changed interfaces are not told".into()
        })
    } else if current < all {
        at_work.then(|| {
            format!("the source index holds {current} of {all} source files as they are now")
        })
    } else {
        let blind = coverage.blind_in_scope;
        (blind > 0).then(|| format!("the source index cannot read {blind} source file(s) in full, mostly for a syntax error, so names in them can be missing"))
    }
}

#[cfg(test)]
#[test]
fn an_index_that_is_late_behind_or_blind_is_a_fault_and_one_nobody_waits_for_is_not() {
    let coverage = |scanned, current_files, blind_in_scope| langspan_core::GraphCoverage {
        indexable_files: 3,
        current_files,
        scanned,
        scan_running: !scanned,
        blind_in_scope,
        ..Default::default()
    };
    for (seen, at_work, fault) in [
        (coverage(false, 0, 0), true, Some("no scan has reached")),
        (coverage(false, 0, 0), false, None),
        (coverage(true, 2, 1), true, Some("holds 2 of 3")),
        (coverage(true, 2, 1), false, None),
        (
            coverage(true, 3, 1),
            false,
            Some("cannot read 1 source file(s)"),
        ),
        (coverage(true, 3, 0), true, None),
    ] {
        let said = index_fault(&seen, at_work);
        let right = match (&said, fault) {
            (Some(said), Some(fault)) => said.contains(fault),
            (said, fault) => said.is_none() && fault.is_none(),
        };
        assert!(right, "{seen:?} {at_work}: {said:?}");
    }
}

fn scan_wait() -> std::time::Duration {
    let real = std::time::Duration::from_secs(60);
    crate::text::test_setting::at_most("LANGSPAN_TEST_SCAN_WAIT_MS", real)
}

fn works_there_since(state: &langspan_core::State, id: &str, wait: std::time::Duration) -> bool {
    let since = u128::from(crate::store::wall_now_ms()).saturating_sub(wait.as_millis());
    langspan_core::live_sessions(state, id)
        .iter()
        .filter_map(|session| state.sessions().get(session))
        .any(|session| u128::from(session.last_contact_wall_ms) <= since)
}

fn state_for_doctor(
    state_dir: &std::path::Path,
) -> Result<langspan_core::State, crate::ipc::client::ClientError> {
    use crate::ipc::client::{ClientError, asking, read_kinds};
    let ask = |command| asking(state_dir, std::time::Instant::now() + status_timeout())(command);
    match ask(Command::Status)? {
        Outcome::Status { state, .. } => read_kinds(state, &ALL_OF, ask),
        Outcome::Error { code, message } => Err(ClientError::Refused(format!("{code}: {message}"))),
        other => Err(ClientError::Refused(format!("unexpected: {other:?}"))),
    }
}

/// Print `doctor`'s findings, as text or `--json`, and its exit code: 1
/// when any needs attention.
fn report(findings: &[(bool, String)], json: bool) -> u8 {
    let problems = findings.iter().filter(|(ok, _)| !ok).count();
    if json {
        println!("{}", findings_json(findings));
    } else {
        for (ok, text) in findings {
            println!("{} {text}", if *ok { "note" } else { "FIX" });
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

/// The source index above 2 GiB, the budget in ADR 0008. It is derived, so
/// the hint is to delete it.
fn source_index_finding(state_dir: &std::path::Path) -> Option<(bool, String)> {
    const BUDGET: u64 = 2 << 30;
    let path = state_dir.join("graph.sqlite3");
    let size = |name: &str| std::fs::metadata(state_dir.join(name)).map_or(0, |meta| meta.len());
    let bytes = size("graph.sqlite3") + size("graph.sqlite3-wal");
    (bytes > BUDGET).then(|| (
        false,
        format!(
            "Source index: {} MiB on disk, above the budget of {} GiB. To reclaim the space, stop the coordinator and delete {}. It is rebuilt from the working trees.",
            bytes >> 20,
            BUDGET >> 30,
            path.display()
        ),
    ))
}

/// A store this build cannot write, read-only.
fn store_writers_finding(state_dir: &std::path::Path) -> Option<(bool, String)> {
    let path = state_dir.join("state.sqlite3");
    if !path.is_file() {
        return None;
    }
    let reason = crate::store::unsupported_store(&path).ok()??;
    Some((false, format!("Store: {reason}")))
}

/// The first event of the log that no longer checks (roadmap J9), read from
/// the store file, or a note when the whole log was not read in time.
fn event_log_finding(
    state_dir: &std::path::Path,
    deadline: std::time::Instant,
) -> Option<(bool, String)> {
    let path = state_dir.join("state.sqlite3");
    if !path.is_file() {
        return None;
    }
    match crate::store::chain::verify_until(&path, deadline) {
        Ok(None) => Some((
            true,
            "Event log: too long to check here. Run `langspan events verify` to check all of it."
                .into(),
        )),
        Ok(Some(verdict)) if verdict.head.is_some() => None,
        Ok(Some(verdict)) => Some((
            false,
            format!(
                "Event log: {}. The log changed after it was written; `langspan events verify` checks it again. The coordinator keeps running: the chain shows a change, it does not prevent one.",
                verdict.text()
            ),
        )),
        Err(error) => Some((
            false,
            format!("Event log: its chain could not be checked: {error}"),
        )),
    }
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
    let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let (ok, text) = event_log_finding(&dir, later).unwrap();
    assert!(!ok && text.contains("broken at event"), "{text}");
    let (ok, text) = event_log_finding(&dir, std::time::Instant::now()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "{text}");
    assert!(text.contains("langspan events verify"), "{text}");
}

/// What `doctor` says about each linked worktree of `root`'s repository with
/// a LangSpan install of its own that the host may not run there
/// (`Vendor::worktree_hooks`, ADR 0003).
fn worktree_install_findings(state_dir: &std::path::Path, root: &std::path::Path) -> Vec<String> {
    use crate::{
        hook::install_at,
        install::{Vendor, WorktreeHooks},
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let list = ["worktree", "list", "--porcelain", "-z"];
    let Ok(listed) = crate::git::output(root, &list, deadline, 1 << 20) else {
        return Vec::new();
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
            let Some((file, _)) = install_at(vendor, state_dir, &tree) else {
                continue;
            };
            if !matches!(vendor.worktree_hooks(), WorktreeHooks::MainOnly) {
                continue;
            }
            let problem = match install_at(vendor, state_dir, &main) {
                None => "has none".into(),
                Some((main_file, registration)) => {
                    match main_install_problem(vendor, &main_file, &registration) {
                        Some(problem) => format!("in {} {problem}", main_file.display()),
                        None => continue,
                    }
                }
            };
            let name = vendor.name();
            findings.push(format!(
                "{name}: nothing coordinates a session started in linked worktree {}: it does not run the hooks in {} but the main checkout's, which {problem}. Run `langspan hooks install {name} --workspace ID --root {} --apply`.",
                tree.display(),
                file.display(),
                main.display()
            ));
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
fn accepts_connections(state_dir: &std::path::Path) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    client::accepts(state_dir, deadline)
}

fn restart_hint(pid: Option<u32>) -> String {
    let stop = match pid {
        Some(pid) => format!("`kill {pid}`"),
        None => "stop the `langspan daemon` process".to_owned(),
    };
    format!(
        "{stop}, and the next agent step starts it again (do it between agents' turns: a restart ends the leases they hold, and each session is coordinated again when it next acts)"
    )
}

/// Each executable in `binaries` (what names it, and its path) of another
/// version than the coordinator's. The version is read from the file
/// (`binary_version::of_file`), never by running it: a project's
/// configuration names it. One finding per executable, naming everything
/// that runs it.
fn version_findings(
    (coordinator, restart): (&str, &str),
    binaries: &[(String, PathBuf)],
) -> Vec<String> {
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
        let what = match binary_version::of_file(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => format!("could not be read for its version: {error}."),
            Ok(None) => format!(
                "does not record its version, so it is not LangSpan or a build from before versions were recorded; the coordinator runs version {coordinator}. Upgrade the binary at that path, or install these again."
            ),
            Ok(Some(version)) if version == coordinator => continue,
            Ok(Some(version)) => match binary_version::order(coordinator, &version) {
                Some(Ordering::Less) => format!(
                    "version {version}; the coordinator, version {coordinator}, is older than this binary; restart it: {restart}."
                ),
                Some(Ordering::Greater) => format!(
                    "version {version}; the coordinator, version {coordinator}, is newer than this binary. Upgrade the binary at that path, or install these again."
                ),
                _ => format!(
                    "version {version}; the coordinator runs version {coordinator}. Run one version: upgrade the binary at that path, then restart the coordinator: {restart}."
                ),
            },
        };
        findings.push(format!("{}: {} {what}", labels.join(", "), path.display()));
    }
    findings
}

fn grok_finding(home: &UserHome) -> Option<(bool, String)> {
    use crate::install::{self, grok};
    let dir = grok::home(&home.home, home.env_path("GROK_HOME"))?;
    let path = grok::hooks_path(&dir);
    let text = match install::read(&path) {
        Ok(Some(settings)) if grok::complete(&settings, grok::managed) => return None,
        Ok(_) => format!(
            "grok: LangSpan's hooks are missing or out of date in {}; run langspan install --apply",
            path.display()
        ),
        Err(error) => format!("grok: {error}"),
    };
    Some((false, text))
}

fn user_skill_findings(
    vendor: crate::install::Vendor,
    files: &crate::install::user_install::HostFiles,
    findings: &mut Vec<(bool, String)>,
) {
    let name = vendor.name();
    if crate::cli::skill::USER_HOSTS.contains(&vendor) {
        let path = crate::cli::skill::path(vendor, &files.config_dir);
        let install = format!("langspan install --hosts {name} --apply");
        let skill = skill_finding(vendor, &path, &install);
        findings.extend(skill.map(|text| (false, text)));
        if vendor == crate::install::Vendor::Codex
            && let Some(problem) = crate::cli::skill::codex_unread(&files.config_dir)
        {
            findings.push((false, format!("{name}: {problem}.")));
        }
    }
}

fn outdated_entry_findings(
    vendor: crate::install::Vendor,
    files: &crate::install::user_install::HostFiles,
) -> impl Iterator<Item = (bool, String)> {
    use crate::install::user_install;
    let name = vendor.name();
    let again = format!("run `langspan install --hosts {name} --apply` again.");
    let default = user_install::detect::names_default_state_dir(vendor, files).then(|| {
        format!("{name}: LangSpan's user-level entries name the default state directory, so they ignore LANGSPAN_STATE_DIR; {again}")
    });
    let removed = user_install::mcp_has_removed_option(vendor, &files.mcp).then(|| {
        format!(
            "{name}: the MCP server in {} has an option this version does not take, so it does not start; {again}",
            files.mcp.display()
        )
    });
    default.into_iter().chain(removed).map(|text| (false, text))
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
                    user_install::detect::install_command(vendor, home, state_dir),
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
        findings.extend(outdated_entry_findings(vendor, &files));
        let again = format!("run `langspan install --hosts {name} --apply` again");
        let mut found = |file: &std::path::Path, problems: Vec<String>| {
            for problem in problems {
                let text = format!("{name}: {}: {problem}.", file.display());
                if !findings.contains(&(false, text.clone())) {
                    findings.push((false, text));
                }
            }
        };
        let here = |dir: &std::path::Path| install::same_directory(dir, state_dir);
        found(
            &files.hooks,
            hook_problems(&missing, &stale, true, true, &again),
        );
        for hook in &hooks {
            let exists = hook.executable.is_file();
            let problems = hook_problems(&[], &[], exists, here(&hook.state_dir), &again);
            found(&files.hooks, problems);
        }
        if let Some(server) = &server {
            let exists = server.executable.is_file();
            let problems = hook_problems(&[], &[], exists, here(&server.state_dir), &again);
            found(&files.mcp, problems);
        }
        match (hooks.is_empty(), server) {
            (true, _) => findings.push((
                false,
                format!(
                    "{name}: the MCP server is registered but the user-level hooks are not installed in {}; run `langspan install --hosts {name} --apply`.",
                    files.hooks.display()
                ),
            )),
            (false, None) => findings.push((
                false,
                format!(
                    "{name}: user-level hooks are installed but the MCP server is not registered in {}; run `langspan install --hosts {name} --apply`.",
                    files.mcp.display()
                ),
            )),
            (false, Some(_)) => {}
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

/// An outdated LangSpan skill in the file at `path`.
fn skill_finding(
    vendor: crate::install::Vendor,
    path: &std::path::Path,
    install: &str,
) -> Option<String> {
    use crate::cli::skill::{State, file_state};
    match file_state(vendor, path) {
        Ok(State::Absent | State::Current | State::Unmanaged) => None,
        Ok(State::Outdated) => Some(format!(
            "{}: the LangSpan skill in {} differs from this version's; run `{install}` to replace it.",
            vendor.name(),
            path.display()
        )),
        Err(error) => Some(error),
    }
}
