//! `langspan install`, `uninstall`, `hooks`, `guidance`, `hosts` and `setup`: the user-level and project installs.

mod brand;
mod grok_flag;
mod overview;
mod own_folders;
mod repository;
pub use overview::overview;
pub use repository::setup_repository;
mod plan;

use super::doctor::doctor;
use super::options::{no_unused_options, presence, switch};
use super::skill;
use super::task_skills::{SHARED, plan_all};
use crate::install::binary_version::VERSION;
use crate::install::user_install::{McpServer, detect::UserHome};
use std::{collections::BTreeMap, path::PathBuf};

pub fn hooks(
    vendor: crate::install::Vendor,
    install: bool,
    state_dir: PathBuf,
    options: &mut BTreeMap<String, String>,
    apply: bool,
) -> Result<u8, crate::Error> {
    use crate::install;
    let root = std::fs::canonicalize(options.remove("--root").ok_or("--root DIR is required")?)
        .map_err(|e| format!("cannot resolve --root: {e}"))?;
    let settings = options
        .remove("--settings")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(vendor.project_hook_files()[0]));
    crate::fs::settings_file::refuse_link(&settings)?;
    let registration = match install {
        true => Some(project_registration(options, &state_dir, &root)?),
        false => None,
    };
    let project_skill = vendor == install::Vendor::Antigravity;
    no_unused_options(options)?;
    if let Some(registration) = &registration {
        langspan_core::validate_request_id(&registration.workspace_id)
            .map_err(|_| "--workspace must be 1..128 ASCII letters, digits, '.', '_' or '-'")?;
    }
    let server = registration.as_ref().map(|registration| McpServer {
        executable: registration.executable.clone(),
        state_dir: registration.state_dir.clone(),
    });
    let registration = registration.as_ref();
    let server = server.as_ref();
    type Plan<'a> =
        Box<dyn Fn(Option<serde_json::Value>) -> Result<serde_json::Value, String> + 'a>;
    let mut files: Vec<(PathBuf, Plan, bool)> = vec![(
        settings,
        Box::new(move |existing| install::plan_for(vendor, existing, registration)),
        false,
    )];
    if let Some(mcp) = vendor.project_mcp_file() {
        files.push((
            root.join(mcp),
            Box::new(move |existing| {
                crate::install::user_install::plan_antigravity(existing, server)
            }),
            true,
        ));
    }
    let parse = |path: &std::path::Path, mcp: bool, bytes: Option<&[u8]>| {
        if mcp {
            install::parse_mcp_json(vendor, path, bytes)
        } else {
            install::parse_json(path, bytes)
        }
    };
    let mut planned_files = Vec::new();
    for (path, plan, mcp) in &files {
        let original = crate::fs::settings_file::read_bytes(path)?;
        let existing = parse(path, *mcp, original.as_deref())?;
        let planned = plan(existing.clone()).map_err(|e| format!("{}: {e}", path.display()))?;
        let unchanged = existing.as_ref() == Some(&planned) || (existing.is_none() && !install);
        planned_files.push((path, plan, *mcp, original, planned, unchanged));
    }
    let mut notes = Vec::new();
    let rule = if project_skill {
        let path = skill::project_path(vendor, &root);
        skill::plan_file(vendor, &path, install, &mut notes)?
    } else {
        None
    };
    for note in notes {
        println!("{note}");
    }
    let mut changed = false;
    for (path, plan, mcp, original, planned, unchanged) in planned_files {
        if unchanged {
            println!("{} already matches; nothing to change.", path.display());
            continue;
        }
        changed = true;
        if apply {
            let replan = |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
                let existing = parse(path, mcp, now)?;
                if existing.is_none() && !install {
                    return Err(format!(
                        "{} was removed meanwhile; nothing to remove",
                        path.display()
                    )
                    .into());
                }
                install::json_bytes(
                    &plan(existing).map_err(|e| format!("{}: {e}", path.display()))?,
                )
            };
            install::write_planned(path, original.as_deref(), &replan)?;
            println!("Wrote {}.", path.display());
        } else {
            println!(
                "Dry run; nothing was written. {} would become:",
                path.display()
            );
            println!("{}", serde_json::to_string_pretty(&planned)?);
        }
    }
    if let Some(rule) = rule.filter(|rule| install || !rule.unchanged()) {
        if rule.unchanged() {
            println!(
                "{} already matches; nothing to change.",
                rule.path.display()
            );
        } else if !apply {
            changed = true;
            println!("Dry run; nothing was written. {}", rule.shown());
        } else if rule.apply()? {
            match rule.planned {
                Some(_) => println!("Wrote {}.", rule.path.display()),
                None => println!("Removed {}.", rule.path.display()),
            }
        }
    }
    if changed && !apply {
        println!("Run the same command with --apply to write it.");
    }
    if vendor == install::Vendor::Codex && install {
        println!(
            "Codex: start and resume Codex in '{}', the resolved root with no symbolic links. Codex trusts a project's hooks only at the exact path they were trusted at, so a session started or resumed under another path for the same directory (a symbolic link, or /tmp for /private/tmp on macOS) runs none of LangSpan's hooks, without a warning.",
            root.display()
        );
    }
    if vendor == install::Vendor::Antigravity && install {
        println!(
            "Antigravity: {} Antigravity's App, CLI and IDE all read these files; `/hooks` in the CLI lists the hooks it loaded. They hold paths on this machine, so keep LangSpan's entries out of a commit.",
            crate::hook::antigravity::VERIFIED
        );
    }
    Ok(0)
}

/// What `hooks install` writes into the project's hook commands, from its
/// options.
fn project_registration(
    options: &mut BTreeMap<String, String>,
    state_dir: &std::path::Path,
    root: &std::path::Path,
) -> Result<crate::install::Registration, crate::Error> {
    use crate::install;
    Ok(install::Registration {
        executable: install::installed_executable(&std::env::current_exe()?)?,
        state_dir: std::path::absolute(state_dir)?,
        workspace_id: options
            .remove("--workspace")
            .ok_or("--workspace ID is required")?,
        root: root.to_path_buf(),
        share_prompt: switch(options, "--prompt-summary")?,
        code_briefing: switch(options, "--code-briefing")?,
        presence: presence(options)?,
    })
}

/// The options a user-level install writes into every hook command, read
/// before the rest are checked; the executable is filled in once known.
fn keeps_prompts_private(home: &UserHome) -> bool {
    use crate::install::{self as hooks, UserRegistration, Vendor};
    type Read<'a> = &'a dyn Fn(&serde_json::Value) -> Option<UserRegistration>;
    let private = |file: &std::path::Path, read: Read| {
        let off = |hook: &serde_json::Value| read(hook).is_some_and(|ours| !ours.share_prompt);
        let settings = hooks::read(file).ok().flatten();
        settings.is_some_and(|settings| !hooks::managed_hooks(&settings, off).is_empty())
    };
    let grok = hooks::grok::home(&home.home, home.env_path("GROK_HOME"));
    grok.is_some_and(|dir| private(&hooks::grok::hooks_path(&dir), &hooks::grok::registration))
        || Vendor::ALL.into_iter().any(|vendor| {
            let read = |hook: &serde_json::Value| hooks::parse_user_hook(vendor, hook);
            private(&home.files(vendor).hooks, &read)
        })
}

fn user_hook_options(
    home: &UserHome,
    options: &mut BTreeMap<String, String>,
    state_dir: &std::path::Path,
) -> Result<crate::install::UserRegistration, crate::Error> {
    Ok(crate::install::UserRegistration {
        executable: PathBuf::new(),
        state_dir: state_dir.to_path_buf(),
        share_prompt: match options.contains_key("--prompt-summary") {
            true => switch(options, "--prompt-summary")?,
            false => !keeps_prompts_private(home),
        },
        presence: presence(options)?,
    })
}

/// Reports which supported hosts LangSpan detects and their registration states.
pub fn hosts_report(
    home: &UserHome,
    state_dir: &std::path::Path,
    json: bool,
) -> Result<u8, crate::Error> {
    let reports = crate::install::user_install::detect::report(home, state_dir);
    if json {
        println!("{}", serde_json::json!({ "hosts": reports }));
        return Ok(0);
    }
    for host in &reports {
        let state = match (host.present, host.user_install) {
            (None, _) => format!(
                "unknown: {}",
                host.error.as_deref().unwrap_or("not readable")
            ),
            (Some(false), _) => "not present".to_owned(),
            (Some(true), crate::install::user_install::detect::UserInstall::Unknown) => format!(
                "present; install unknown: {}",
                host.error.as_deref().unwrap_or("not readable")
            ),
            (Some(true), install) => format!(
                "present; user-level install: {}",
                serde_json::to_value(install)?
                    .as_str()
                    .unwrap_or_default()
                    .replace('_', " ")
            ),
        };
        println!("{}: {state}", host.name);
        println!("  Configuration directory: {}", host.config_dir.display());
        if let Some(next) = &host.next_step {
            println!("  to install: {next}");
        }
    }
    Ok(0)
}

enum Planned {
    /// The existing value, the planned value, and what a dry run shows in
    /// place of the whole planned file, if not all of it.
    Json(Option<serde_json::Value>, serde_json::Value, Option<String>),
    Text(Option<String>, String, Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemovePolicy {
    Never,
    EmptyJsonObject,
    EmptyBytes,
}

impl RemovePolicy {
    fn removes(self, bytes: &[u8]) -> bool {
        match self {
            Self::Never => false,
            Self::EmptyJsonObject => crate::install::json_left_empty(bytes),
            Self::EmptyBytes => bytes.is_empty(),
        }
    }
}

/// A file's path, its plan, the bytes the plan was made from, how to make
/// it again from other bytes, and, on uninstall of a file LangSpan may have
/// created, which planned bytes mean nothing is left so the file is removed.
struct FilePlan<'a> {
    path: PathBuf,
    tool: &'static str,
    holds: &'static str,
    planned: Planned,
    original: Option<Vec<u8>>,
    replan: Box<crate::install::Planner<'a>>,
    remove: RemovePolicy,
}

/// What was not done. Without a tool's hooks or tools the command fails.
#[derive(Default)]
struct Missing {
    install: bool,
    tools: Vec<String>,
    notes: Vec<String>,
    skills: Vec<(PathBuf, String)>,
}

impl Missing {
    fn file(&mut self, tool: &str, holds: &str, error: &crate::Error) {
        let part = holds.split([',', ':']).next().unwrap_or(holds);
        let line = match self.install {
            true => format!("{tool} is without {part}: {error}"),
            false => format!("{tool} still has {part}: {error}"),
        };
        match [HOOKS, TOOLS].contains(&holds) {
            true => self.tools.push(line),
            false => self.notes.push(line),
        }
    }

    fn planned<T>(&mut self, tool: &str, holds: &str, plan: Result<T, crate::Error>) -> Option<T> {
        plan.map_err(|error| self.file(tool, holds, &error)).ok()
    }

    fn skill(&mut self, path: &std::path::Path, applied: Result<bool, crate::Error>) -> bool {
        applied.unwrap_or_else(|error| {
            self.skills.push((path.to_owned(), error.to_string()));
            false
        })
    }

    fn show(&self) {
        for note in &self.notes {
            println!("{}", brand::literal(note));
        }
        if let Some((_, why)) = self.skills.first() {
            let paths: Vec<_> = self
                .skills
                .iter()
                .map(|(path, _)| path.display().to_string())
                .collect();
            let left = if self.install {
                "missing"
            } else {
                "still there"
            };
            println!(
                "LangSpan's instructions for the agent are {left} in {} ({why}).",
                brand::literal(paths.join(", "))
            );
        }
    }
}

fn program_to_enter(install: bool) -> Result<PathBuf, crate::Error> {
    use crate::install::{installed_executable, user_install::check_name};
    let executable = installed_executable(&std::env::current_exe()?)?;
    if install {
        check_name(&executable)?;
    }
    Ok(executable)
}

fn unless_without(without: &[String], code: u8) -> Result<u8, crate::Error> {
    match without {
        [] => Ok(code),
        _ => Err(without.join("; ").into()),
    }
}

/// `guidance`: print LangSpan's block for AGENTS.md and similar files, or
/// write it into (`install`) or take it out of (`remove`) one file of the
/// owner's repository. A dry run unless `--apply`. Needs no coordinator.
pub fn guidance(
    args: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
    apply: bool,
) -> Result<u8, crate::Error> {
    use crate::install::guidance;
    if json {
        return Err("--json is not valid for guidance; it prints text".into());
    }
    options.remove("--state-dir");
    let install = match args {
        [] => {
            if let Some(name) = options.remove("--format").filter(|name| name != "agents") {
                return Err(format!("--format {name}: expected agents").into());
            }
            no_unused_options(options)?;
            if apply {
                return Err("--apply is valid for `guidance install` and `guidance remove`".into());
            }
            print!("{}", guidance::block());
            return Ok(0);
        }
        [action] if action == "install" => true,
        [action] if action == "remove" => false,
        _ => {
            return Err("usage: langspan guidance [--format agents] | guidance install --root DIR --file FILE [--create] [--apply] | guidance remove --root DIR --file FILE [--apply]".into());
        }
    };
    let root = options
        .remove("--root")
        .ok_or("guidance install and remove need --root DIR, the repository")?;
    let file = options
        .remove("--file")
        .ok_or("guidance install and remove need --file FILE, such as AGENTS.md")?;
    let create = options.remove("--create").is_some();
    if create && !install {
        return Err("--create is valid only for `guidance install`".into());
    }
    no_unused_options(options)?;
    let path = guidance::target(std::path::Path::new(&root), &file)?;
    let plan = guidance::plan_file(&path, install, create)?;
    if plan.unchanged() {
        println!(
            "{}",
            if install {
                format!("{file} already has LangSpan's block; nothing changed.")
            } else {
                format!("{file} has no LangSpan block; nothing changed.")
            }
        );
        return Ok(0);
    }
    if !apply {
        print!("{}", plan.diff());
        if plan.planned.is_none() {
            println!("{file} would be removed: it held only LangSpan's block.");
        }
        println!(
            "dry run: add --apply to {} {file}",
            if install { "write" } else { "change" }
        );
        return Ok(0);
    }
    plan.apply()?;
    println!(
        "{}",
        match (install, plan.planned.is_some()) {
            (true, _) => format!("wrote LangSpan's block to {file}"),
            (false, true) => format!("removed LangSpan's block from {file}"),
            (false, false) => format!("removed {file}: it held only LangSpan's block"),
        }
    );
    Ok(0)
}

/// How `user_install` runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Show the plan and how to apply it.
    DryRun,
    /// Show the plan only: `setup --verbose` says how to apply it.
    Plan,
    /// One line per file, no file's text: `setup` says how to apply it.
    Brief,
    Apply,
    /// Apply, and leave how to work to setup's last lines.
    ApplyInSetup,
}

/// Selects detected hosts for this coordinator. A named host remains an
/// explicit choice, and one with an unreadable file is planned file by file.
fn found_hosts(
    home: &UserHome,
    state_dir: &std::path::Path,
) -> Result<Vec<crate::install::Vendor>, crate::Error> {
    use crate::{install::Vendor, install::user_install::detect};
    let mut selected = Vec::new();
    let mut elsewhere = Vec::new();
    for vendor in Vendor::ALL {
        let report = detect::inspect(vendor, home, state_dir);
        if let Some(error) = report.error.filter(|_| report.present != Some(true)) {
            return Err(format!("Cannot inspect {}: {error}", vendor.name()).into());
        }
        if report.user_install == detect::UserInstall::OtherStateDir {
            elsewhere.push(vendor.name());
        } else if report.present == Some(true) {
            selected.push(vendor);
        }
    }
    if selected.is_empty() && !elsewhere.is_empty() {
        return Err(format!("These agents use a different coordinator: {}. To select an agent explicitly, use --hosts.", elsewhere.join(", ")).into());
    }
    Ok(selected)
}

fn no_host(home: &UserHome) -> crate::Error {
    format!(
        "No supported coding agent found in {}. Start your agent once, then run this again, or use --hosts with claude-code, codex or antigravity. For Grok Build alone, use --hosts '' --grok yes.",
        home.home.display()
    )
    .into()
}

fn langspan_status(command: &str) -> bool {
    crate::install::user_install::is_langspan_status_line(
        &serde_json::json!({"type": "command", "command": command}),
    )
}

#[cfg(target_os = "macos")]
fn codex_socket_profile(
    dir: &std::path::Path,
    state: &std::path::Path,
    previous: Option<&std::path::Path>,
    install: bool,
    notes: &mut Vec<String>,
) -> Result<Option<FilePlan<'static>>, crate::Error> {
    use crate::install::user_install::codex_read_only_profile;
    let path = dir.join("langspan.config.toml");
    let original = crate::fs::settings_file::read_bytes(&path)?;
    let existing = crate::install::parse_text(&path, original.as_deref())?;
    let profile = codex_read_only_profile(state)?;
    let prior = previous.map(codex_read_only_profile).transpose()?;
    let ours = |s: &String| *s == profile || prior.as_ref() == Some(s);
    if existing.as_ref().is_some_and(|s| !ours(s)) {
        notes.push(format!("Keeping custom Codex profile {}.", path.display()));
        return Ok(None);
    }
    if install {
        notes.push("Use `codex -p langspan` for a read-only shell with access to the coordinator socket. Legacy sandbox_mode settings override this profile.".into());
    }
    let planned = if install { profile } else { String::new() };
    let expected = original.clone();
    let bytes = planned.as_bytes().to_vec();
    Ok(Some(FilePlan {
        path,
        tool: crate::install::Vendor::Codex.display_name(),
        holds: "a profile for `codex -p langspan`: read-only, and allowed to reach LangSpan's coordinator",
        planned: Planned::Text(existing, planned, None),
        original,
        replan: Box::new(move |now| {
            if now != expected.as_deref() {
                return Err("Codex socket profile changed during installation; run again".into());
            }
            Ok(bytes.clone())
        }),
        remove: RemovePolicy::EmptyBytes,
    }))
}

fn grok_status_line<'a>(
    dir: &std::path::Path,
    choice: &crate::install::user_install::StatusLineChoice,
    notes: &mut Vec<String>,
) -> Result<Option<FilePlan<'a>>, crate::Error> {
    use crate::install::{self as hooks, user_install, user_install::StatusLineChoice};
    let wanted = match choice {
        StatusLineChoice::On {
            executable,
            state_dir,
            ..
        } => Some(crate::install::user_install::status_line_command(
            executable, state_dir,
        )),
        StatusLineChoice::Off => None,
    };
    let path = dir.join("config.toml");
    if path.is_symlink() {
        notes.extend(user_install::left_alone(
            &path,
            user_install::not_ours(&path),
            wanted.is_some(),
        ));
        return Ok(None);
    }
    let original = crate::fs::settings_file::read_bytes(&path)?;
    let existing = hooks::parse_text(&path, original.as_deref())?;
    let (planned, note) =
        hooks::grok::plan_status_line(existing.as_deref(), wanted.as_deref(), &langspan_status)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    let asked = matches!(choice, StatusLineChoice::On { asked: true, .. });
    let without = hooks::grok::plan_status_line(existing.as_deref(), None, &langspan_status)?.0;
    if note.is_none()
        && wanted.is_some()
        && !asked
        && hooks::grok::hooks_path(dir).is_file()
        && without == existing.as_deref().unwrap_or_default()
    {
        notes.push(crate::install::user_install::stays_off("Grok Build"));
        return Ok(None);
    }
    notes.extend(note);
    if planned == existing.as_deref().unwrap_or_default() {
        return Ok(None);
    }
    let shown = format!(
        "{}(only this table changes; the rest of the file is kept as it is and not shown)",
        wanted.as_deref().map_or_else(
            || "  without [ui.status_line]\n".to_owned(),
            hooks::grok::status_block
        )
    );
    let target = path.clone();
    let replan = move |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
        let existing = hooks::parse_text(&target, now)?;
        let (planned, _) =
            hooks::grok::plan_status_line(existing.as_deref(), wanted.as_deref(), &langspan_status)
                .map_err(|e| format!("{}: {e}", target.display()))?;
        Ok(planned.into_bytes())
    };
    Ok(Some(FilePlan {
        path,
        tool: GROK,
        holds: STATUS_LINE,
        planned: Planned::Text(existing, planned, Some(shown)),
        original,
        replan: Box::new(replan),
        remove: RemovePolicy::EmptyBytes,
    }))
}

/// `install` / `uninstall`: LangSpan's user-level hooks and MCP server entry
/// for each chosen host, and on uninstall the coordinator.
/// Every file is planned before anything is written, and none stops another.
fn user_install(
    install: bool,
    options: &mut BTreeMap<String, String>,
    mode: Mode,
) -> Result<(usize, Option<serde_json::Value>, Vec<String>), crate::Error> {
    use crate::{install as hooks, install::Vendor, install::user_install};
    let apply = mode.applies();
    let home = UserHome::new(options.remove("--home").map(PathBuf::from))?;
    let state_dir = std::path::absolute(home.state_dir(options.remove("--state-dir")))?;
    let asked = options.contains_key("--prompt-summary");
    let hook_options = user_hook_options(&home, options, &state_dir)?;
    let private = install && !asked && !hook_options.share_prompt;
    let hosts = options.remove("--hosts");
    let purge = options.remove("--purge").is_some();
    let leftover =
        own_folders::leftover(&home.home, &state_dir, purge, (install, hosts.is_none()))?;
    let status_line = options.remove("--statusline");
    if status_line.is_some() && !install {
        return Err(
            "--statusline is valid only for `install`; `uninstall` always removes LangSpan's status line"
                .into(),
        );
    }
    let grok_choice = grok_flag::take(options)?;
    no_unused_options(options)?;
    let grok_only = grok_flag::allows_empty(grok_choice);
    let every_host = !install && hosts.is_none();
    let vendors: Vec<Vendor> = match hosts {
        Some(list) if list.trim().is_empty() && grok_only => Vec::new(),
        Some(list) => list
            .split(',')
            .map(|name| {
                Vendor::from_name(name.trim()).ok_or_else(|| {
                    format!(
                        "unknown host {:?}; choose claude-code, codex or antigravity. For Grok Build alone, use --hosts '' --grok yes",
                        name.trim()
                    )
                })
            })
            .collect::<Result<_, _>>()?,
        None => found_hosts(&home, &state_dir)?,
    };
    if vendors.is_empty() && install && !grok_only {
        return Err(no_host(&home));
    }
    let executable = program_to_enter(install)?;
    let status_line_named = status_line.is_some();
    let status_line = match (install, status_line.as_deref()) {
        (false, _) => user_install::StatusLineChoice::Off,
        (true, None | Some("on")) => user_install::StatusLineChoice::On {
            executable: executable.clone(),
            state_dir: state_dir.clone(),
            asked: status_line_named,
        },
        (true, Some("off")) => user_install::StatusLineChoice::Off,
        (true, Some(other)) => {
            return Err(format!("--statusline takes on or off, not {other:?}").into());
        }
    };
    let grok = if install && grok_choice == grok_flag::Choice::Yes {
        home.detected_grok_home()
    } else {
        hooks::grok::home(&home.home, home.env_path("GROK_HOME"))
    };
    grok_flag::require_home(grok_choice, grok.as_deref())?;
    let grok_status = grok.as_ref().filter(|_| {
        if vendors.contains(&Vendor::ClaudeCode) {
            grok_flag::beside_claude(grok_choice)
        } else {
            grok_only || (every_host && grok_flag::beside_claude(grok_choice))
        }
    });
    let mut notes: Vec<String> = Vec::new();
    notes.extend(private.then(|| {
        "Prompt summaries stay off; `langspan install --prompt-summary on` shares them.".into()
    }));
    let mut missing = Missing {
        install,
        ..Missing::default()
    };
    if vendors.is_empty() && grok_status.is_none() {
        println!(
            "No supported coding agent found in {}. No agent files change.",
            home.home.display()
        );
    }
    if status_line_named
        && install
        && grok_status.is_none()
        && !vendors.contains(&Vendor::ClaudeCode)
    {
        return Err(
            "--statusline needs Claude Code (--hosts claude-code) or Grok Build (--hosts '' --grok yes)"
                .into(),
        );
    }
    let status_line = &status_line;
    let registration = install.then(|| hooks::UserRegistration {
        executable: executable.clone(),
        ..hook_options
    });
    let server = install.then(|| user_install::McpServer {
        executable: executable.clone(),
        state_dir: state_dir.clone(),
    });
    let server = server.as_ref();
    let mut plans: Vec<FilePlan> = Vec::new();
    let registration = registration.as_ref();
    let hooks_remove = if install {
        RemovePolicy::Never
    } else {
        RemovePolicy::EmptyJsonObject
    };
    if let Some(dir) = grok_status {
        let line = grok_status_line(dir, status_line, &mut notes);
        plans.extend(missing.planned(GROK, STATUS_LINE, line).flatten());
    }
    for &vendor in &vendors {
        let files = home.files(vendor);
        let native = grok
            .as_ref()
            .filter(|_| vendor == Vendor::ClaudeCode && grok_flag::beside_claude(grok_choice));
        for (hook_path, is_grok) in std::iter::once((files.hooks.clone(), false))
            .chain(native.map(|dir| (hooks::grok::hooks_path(dir), true)))
        {
            let plan_file = move |existing: Option<serde_json::Value>| {
                if is_grok {
                    return Ok((hooks::grok::plan(existing, registration)?, None));
                }
                if vendor == Vendor::ClaudeCode {
                    return user_install::plan_claude_settings(existing, registration, status_line);
                }
                Ok((hooks::plan_user_for(vendor, existing, registration)?, None))
            };
            let tool = if is_grok { GROK } else { vendor.display_name() };
            let file = plan::hook_file((hook_path, tool), hooks_remove, plan_file);
            if let Some((file, note)) = missing.planned(tool, HOOKS, file) {
                plans.push(file);
                notes.extend(note);
            }
        }
        let tool = vendor.display_name();
        let original = crate::fs::settings_file::read_bytes(&files.mcp);
        let Some(original) = missing.planned(tool, TOOLS, original) else {
            continue;
        };
        match vendor {
            Vendor::ClaudeCode if install || original.is_some() => {
                let file = claude_tools(files.mcp.clone(), original, server, hooks_remove);
                plans.extend(missing.planned(tool, TOOLS, file));
            }
            Vendor::ClaudeCode => {}
            Vendor::Antigravity => {
                let file = antigravity_tools(files.mcp.clone(), original, server, hooks_remove);
                plans.extend(missing.planned(tool, TOOLS, file));
                if install {
                    notes.push(format!(
                        "Antigravity: {} Its App, CLI and IDE all read these files.",
                        crate::hook::antigravity::VERIFIED
                    ));
                }
            }
            Vendor::Codex => {
                #[cfg(target_os = "macos")]
                {
                    let prior = hooks::parse_text(&files.mcp, original.as_deref())
                        .ok()
                        .flatten();
                    let prior = prior.and_then(|text| user_install::parse_codex(&text).ok()?);
                    let profile = codex_socket_profile(
                        &files.config_dir,
                        &state_dir,
                        prior.as_ref().map(|s| s.state_dir.as_path()),
                        install,
                        &mut notes,
                    );
                    plans.extend(missing.planned(tool, PROFILE, profile).flatten());
                }
                let file = codex_tools(files.mcp.clone(), original, server);
                plans.extend(missing.planned(tool, TOOLS, file));
                if install && matches!(mode, Mode::DryRun | Mode::Apply) {
                    notes.push("Codex runs a new or changed hook only after you review and trust it with /hooks.".into());
                } else if !install && let Ok(Some(settings)) = hooks::read(&files.hooks) {
                    notes.extend(crate::cli::codex_hooks::kept_approval(
                        &files.hooks,
                        &files.mcp,
                        &settings,
                    ));
                }
            }
        }
    }
    let alone = grok_flag::with_every_host(every_host, grok_choice);
    let file = grok_flag::standalone(install, alone, &vendors, grok.as_deref(), registration);
    if let Some((file, note)) = missing.planned(GROK, HOOKS, file).flatten() {
        plans.push(file);
        notes.extend(note);
    }
    let (mut skills, mut task_skills) = (Vec::new(), Vec::new());
    let program = install.then_some(executable.as_path());
    let shared = install && (grok_status.is_some() || vendors != [Vendor::ClaudeCode]);
    for &vendor in &vendors {
        let dir = &home.files(vendor).config_dir;
        let path = skill::path(vendor, dir);
        skills.extend(skill::plan_file(vendor, &path, install, &mut notes)?);
        if vendor == Vendor::ClaudeCode {
            task_skills.extend(plan_all(dir, program, &mut notes));
        }
    }
    let grok_stays = (grok.as_deref().map(hooks::grok::hooks_path))
        .is_some_and(|hooks| hooks.is_file() && plans.iter().all(|plan| plan.path != hooks));
    let kept =
        !install && !every_host && (grok_stays || others_connected(&home, &state_dir, &vendors));
    if shared || !(install || kept) {
        task_skills.extend(plan_all(&home.home.join(SHARED), program, &mut notes));
    }
    let output = plan::FileOutput::new(mode);
    let host_files = output.host_files(&plans, install, &mut missing)?;
    let mut changed = host_files.len() + output.skills(&skills, install, &mut missing);
    changed += output.task_skills(&task_skills, install, &mut missing);
    let program = (executable.as_path(), state_dir.as_path());
    if !kept {
        let push = push_hook(&home, program, install, &output);
        changed += missing.planned("Git", PUSH, push).unwrap_or(0);
    }
    if !install {
        changed += stop_coordinator(&state_dir, apply)?;
    }
    if leftover.is_some() && !missing.tools.is_empty() {
        missing
            .tools
            .push("The program and its state stay, because a tool still calls it.".into());
    } else if let Some(leftover) = &leftover {
        let (removed, lines) = leftover.finish(&executable, apply)?;
        changed += removed;
        for line in lines {
            println!("{line}");
        }
    }
    if changed > 0 && mode == Mode::DryRun {
        println!("Dry run; nothing was written. Run the same command with --apply to write it.");
    }
    notes.extend((install && mode == Mode::Apply).then(|| ONE_CHECKOUT.to_owned()));
    missing.notes.splice(..0, notes);
    missing.show();
    if install && matches!(mode, Mode::DryRun | Mode::Apply) {
        show_grok_import(&home);
    }
    if !install && apply && changed > 0 {
        println!(
            "Start a new session in each coding tool that is open: until then it still calls LangSpan."
        );
    }
    let codex_hooks = changed_json(plans, &host_files, &home.files(Vendor::Codex).hooks);
    Ok((changed, codex_hooks, missing.tools))
}

fn claude_tools<'a>(
    path: PathBuf,
    original: Option<Vec<u8>>,
    server: Option<&'a crate::install::user_install::McpServer>,
    remove: RemovePolicy,
) -> Result<FilePlan<'a>, crate::Error> {
    use crate::install::{self as hooks, user_install};
    let existing = hooks::parse_json(&path, original.as_deref())?;
    let fresh = existing.is_none().then(|| serde_json::json!({}));
    let target = path.clone();
    let plan = move |now: Option<serde_json::Value>| -> Result<serde_json::Value, crate::Error> {
        let now = now.or_else(|| fresh.clone()).ok_or_else(|| {
            format!(
                "{} was removed while LangSpan was writing it; nothing was written",
                target.display()
            )
        })?;
        user_install::plan_claude(now, server)
            .map_err(|e| format!("{}: {e}", target.display()).into())
    };
    let planned = plan(existing.clone())?;
    let name = user_install::SERVER_NAME;
    let entry = match planned.get("mcpServers").and_then(|all| all.get(name)) {
        Some(entry) => format!(
            "\"mcpServers\": {{ \"{name}\": {} }}",
            serde_json::to_string(entry)?
        ),
        None => format!("without \"mcpServers\".\"{name}\""),
    };
    let shown = format!(
        "  {entry}\n(only this entry changes; the rest of the file is kept as it is and not shown)"
    );
    let target = path.clone();
    Ok(FilePlan {
        path,
        tool: hooks::Vendor::ClaudeCode.display_name(),
        holds: TOOLS,
        planned: Planned::Json(existing, planned, Some(shown)),
        original,
        replan: Box::new(move |now| hooks::json_bytes(&plan(hooks::parse_json(&target, now)?)?)),
        remove,
    })
}

const HOOKS: &str = "LangSpan's hooks, which run it while the tool works";
const TOOLS: &str = "LangSpan's tools, as an MCP server";
const STATUS_LINE: &str = "LangSpan's status line";
const PUSH: &str = "LangSpan's check before each push";
const PROFILE: &str = "the profile for `codex -p langspan`";
const GROK: &str = "Grok Build";

fn antigravity_tools<'a>(
    path: PathBuf,
    original: Option<Vec<u8>>,
    server: Option<&'a crate::install::user_install::McpServer>,
    remove: RemovePolicy,
) -> Result<FilePlan<'a>, crate::Error> {
    use crate::install::{self as hooks, Vendor::Antigravity, user_install};
    let target = path.clone();
    let plan = move |now: Option<&[u8]>| -> Result<_, crate::Error> {
        let existing = hooks::parse_mcp_json(Antigravity, &target, now)?;
        let planned = user_install::plan_antigravity(existing.clone(), server)
            .map_err(|e| format!("{}: {e}", target.display()))?;
        Ok((existing, planned))
    };
    let (existing, planned) = plan(original.as_deref())?;
    Ok(FilePlan {
        path,
        tool: Antigravity.display_name(),
        holds: TOOLS,
        planned: Planned::Json(existing, planned, None),
        original,
        replan: Box::new(move |now| hooks::json_bytes(&plan(now)?.1)),
        remove,
    })
}

fn codex_tools<'a>(
    path: PathBuf,
    original: Option<Vec<u8>>,
    server: Option<&'a crate::install::user_install::McpServer>,
) -> Result<FilePlan<'a>, crate::Error> {
    use crate::install::{self as hooks, user_install};
    let target = path.clone();
    let plan = move |now: Option<&[u8]>| -> Result<_, crate::Error> {
        let existing = hooks::parse_text(&target, now)?;
        let planned = user_install::plan_codex(existing.as_deref(), server)
            .map_err(|e| format!("{}: {e}", target.display()))?;
        Ok((existing, planned))
    };
    let (existing, planned) = plan(original.as_deref())?;
    Ok(FilePlan {
        path,
        tool: hooks::Vendor::Codex.display_name(),
        holds: TOOLS,
        planned: Planned::Text(existing, planned, None),
        original,
        replan: Box::new(move |now| Ok(plan(now)?.1.into_bytes())),
        remove: match server {
            Some(_) => RemovePolicy::Never,
            None => RemovePolicy::EmptyBytes,
        },
    })
}

pub fn install(
    install: bool,
    options: &mut BTreeMap<String, String>,
    mode: Mode,
) -> Result<u8, crate::Error> {
    let (_, _, without) = user_install(install, options, mode)?;
    unless_without(&without, 0)
}

fn changed_json(
    plans: Vec<FilePlan>,
    changed: &[PathBuf],
    path: &std::path::Path,
) -> Option<serde_json::Value> {
    plans.into_iter().find_map(|plan| match plan.planned {
        Planned::Json(_, planned, _) if plan.path == path => {
            changed.contains(&plan.path).then_some(planned)
        }
        _ => None,
    })
}

fn show_grok_import(home: &UserHome) {
    use crate::install::{Vendor, grok};
    if let Some(dir) = grok::home(&home.home, home.env_path("GROK_HOME"))
        && let Some((off, finding)) = grok::import_finding(
            &home.files(Vendor::ClaudeCode).hooks,
            &dir,
            home.env_value("GROK_CLAUDE_HOOKS_ENABLED").as_deref(),
        )
    {
        println!("{} {finding}", if off { "ok" } else { "warning" });
    }
}

/// Whether a coordinator accepts connections, started here if none did.
pub fn start_coordinator(state_dir: &std::path::Path, until: std::time::Instant) -> bool {
    let _ = crate::ipc::client::START.set(|state_dir, until| {
        before_the_next_start();
        start_coordinator(state_dir, until)
    });
    let outcome = start_for(None, state_dir, until);
    if let Some(line) = outcome.log_line(state_dir) {
        crate::text::log_line::log_json(&line);
    }
    outcome.is_ready()
}

fn before_the_next_start() {
    let next = std::time::Instant::now() + std::time::Duration::from_millis(10);
    crate::process::bounded::wait_for_deadline(next);
}

pub fn start_for_a_command(state_dir: &std::path::Path) {
    let _ = crate::ipc::client::START.set(|state_dir, until| {
        before_the_next_start();
        start_for(None, state_dir, until).is_ready()
    });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    start_for(None, state_dir, until);
}

fn start_for(
    home: Option<&UserHome>,
    state_dir: &std::path::Path,
    until: std::time::Instant,
) -> crate::ipc::autostart::Outcome {
    use crate::ipc::autostart::{Outcome, ensure};
    let explicit = home
        .filter(|home| home.explicit())
        .map(|home| home.home.as_path());
    std::path::absolute(state_dir)
        .and_then(|state_dir| {
            let executable = crate::install::installed_executable(&std::env::current_exe()?)?;
            Ok(ensure(&state_dir, &executable, explicit, until))
        })
        .unwrap_or_else(|error| Outcome::Failed(format!("cannot find this executable: {error}")))
}

/// `setup`: one plan for the user-level install with the skill, the
/// state directory; one question; then the install, a running coordinator
/// and `doctor`.
pub fn setup(options: &mut BTreeMap<String, String>, json: bool) -> Result<u8, crate::Error> {
    if json {
        return Err(
            "--json is not valid for `setup`; run `langspan doctor --json` after it".into(),
        );
    }
    let yes = options.remove("--yes").is_some();
    let verbose = options.remove("--verbose").is_some();
    plan_and_apply(options, yes, verbose, false)
}

fn preview(home: &UserHome) -> Result<u8, crate::Error> {
    let mut options = BTreeMap::new();
    if home.explicit() {
        options.insert("--home".into(), home.home.to_string_lossy().into_owned());
    }
    plan_and_apply(&mut options, false, false, true)
}

fn plan_and_apply(
    options: &mut BTreeMap<String, String>,
    yes: bool,
    verbose: bool,
    preview: bool,
) -> Result<u8, crate::Error> {
    let digest = options.remove("--trust-codex-hooks");
    super::ready::needs_codex(digest.as_deref())?;
    let home = UserHome::new(options.get("--home").map(PathBuf::from))?;
    let state_dir = std::path::absolute(home.state_dir(options.get("--state-dir").cloned()))?;
    if !options.contains_key("--hosts") {
        let hosts = found_hosts(&home, &state_dir)?;
        if !options.contains_key("--grok") && home.detected_grok_home().is_some() {
            options.insert("--grok".into(), "yes".into());
        }
        if hosts.is_empty() && options.get("--grok").is_none_or(|grok| grok != "yes") {
            return Err(no_host(&home));
        }
        options.insert(
            "--hosts".into(),
            hosts
                .iter()
                .map(|host| host.name())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    let tools = chosen_tools(options);
    let takes_status_line = options
        .get("--hosts")
        .is_some_and(|hosts| hosts.split(',').any(|name| name.trim() == "claude-code"))
        || options.get("--grok").is_some_and(|grok| grok == "yes");
    crate::ipc::autostart::check_state_dir(&state_dir)?;
    let executable = crate::install::installed_executable(&std::env::current_exe()?)?;
    println!("LangSpan setup for {}", brand::literal(home.home.display()));
    println!("State directory: {}", brand::literal(state_dir.display()));
    println!("Hook and MCP files:");
    let mode = if verbose { Mode::Plan } else { Mode::Brief };
    let mut plan_options = options.clone();
    let (files, codex_hooks, mut without) = user_install(true, &mut plan_options, mode)?;
    for tool in &without {
        println!("{}", brand::literal(tool));
    }
    if takes_status_line
        && options
            .get("--statusline")
            .is_none_or(|choice| choice == "on")
    {
        println!(
            "Status line: `langspan statusline` in each tool that has none, unless you turned it off; one you already have is kept. Leave it out with --statusline off."
        );
    }
    let earlier = earlier_coordinator(&state_dir);
    println!("Coordinator:\n  {}", plan::started_by(&state_dir));
    if let Some(version) = &earlier {
        println!(
            "  The coordinator that runs now is version {version}; it is replaced by this one, version {VERSION}."
        );
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let set_up = without.is_empty()
        && files == 0
        && earlier.is_none()
        && start_for(Some(&home), &state_dir, until).is_ready();
    let codex = super::ready::Codex::check(&home, &state_dir, &executable, codex_hooks);
    codex.show();
    if let Some(digest) = &digest
        && let Some(refusal) = codex.refuses(digest)
    {
        println!("{refusal}");
        return Ok(1);
    }
    let waiting = codex.waiting();
    if set_up && waiting.is_none() {
        show_grok_import(&home);
        println!("Already set up; nothing to change.");
        next_steps(&tools);
        return Ok(u8::from(!codex.settle(digest.as_deref())?));
    }
    if !verbose && files > 0 {
        println!("Run `langspan setup --verbose` to see each file's full text first.");
    }
    if preview {
        println!("Nothing was changed. To set this up, run: langspan setup");
        return unless_without(&without, 0);
    }
    let terminal = super::ready::on_a_terminal();
    if !yes && !(set_up && terminal) {
        if !terminal {
            println!(
                "Not run from a terminal and no --yes, so nothing was changed. Run `langspan setup --yes` to apply this plan."
            );
            if let Some(digest) = waiting {
                println!(
                    "To also approve exactly the Codex hooks shown above, add `--trust-codex-hooks {digest}`."
                );
            }
            show_grok_import(&home);
            return unless_without(&without, 0);
        }
        if !super::confirmed("Set this up? [Y/n] ", true)? {
            println!("Nothing was changed.");
            show_grok_import(&home);
            return Ok(0);
        }
    }
    if files > 0 {
        without = user_install(true, options, Mode::ApplyInSetup)?.2;
    }
    let named = home.explicit().then_some(home.home.as_path());
    crate::ipc::autostart::remember_environment(&state_dir, named)?;
    let approved = codex.settle(digest.as_deref())?;
    if earlier.is_some() {
        stop_coordinator(&state_dir, true)?;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let started = crate::ipc::autostart::ensure(&state_dir, &executable, named, deadline);
    plan::show_start(started, &state_dir);
    println!("langspan doctor:");
    doctor(&state_dir, None, &home, false, false)?;
    next_steps(&tools);
    if !approved {
        println!(
            "LangSpan is set up, except that Codex has not approved its hooks and runs none of them yet. The next `langspan setup` asks again. To take LangSpan out of Codex, run `langspan uninstall --hosts codex --apply`."
        );
    }
    unless_without(&without, u8::from(!approved))
}

fn earlier_coordinator(state_dir: &std::path::Path) -> Option<String> {
    use langspan_core::{Command, Outcome};
    let asked = crate::protocol::Request::new("setup", Command::Version);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let answer = crate::ipc::client::call_until(state_dir, &asked, until).ok()?;
    let Outcome::Version { version, .. } = answer.outcome else {
        return None;
    };
    let order = crate::install::binary_version::order(&version, VERSION);
    (order == Some(std::cmp::Ordering::Less)).then_some(version)
}

fn chosen_tools(options: &BTreeMap<String, String>) -> String {
    let mut tools = options.get("--hosts").cloned().unwrap_or_default();
    if options.get("--grok").is_some_and(|grok| grok == "yes") {
        tools.push(',');
        tools.push_str(crate::hosts::vendor::GROK_BUILD);
    }
    tools
}

fn next_steps(tools: &str) {
    println!("{ONE_CHECKOUT}");
    for tool in tools.split(',').filter(|tool| !tool.is_empty()) {
        let review = if tool == crate::install::Vendor::Codex.name() {
            " If it asks about LangSpan's hooks, review them in /hooks."
        } else {
            ""
        };
        println!(
            "Next, {}: start a new session in your repository.{review}",
            crate::hosts::display_name(tool)
        );
    }
}

/// How to work, after `install --apply` and before setup's last line: one
/// checkout is the default, worktrees the alternative (ADR 0046).
const ONE_CHECKOUT: &str =
    "Run your agents in one checkout: LangSpan refuses their overlapping edits.";

/// An uninstall then leaves Git's push check and the start skill.
fn others_connected(
    home: &UserHome,
    state_dir: &std::path::Path,
    named: &[crate::install::Vendor],
) -> bool {
    use crate::install::{Vendor, user_install::detect};
    let mut others = (Vendor::ALL.into_iter()).filter(|vendor| !named.contains(vendor));
    others.any(|vendor| {
        matches!(
            detect::inspect(vendor, home, state_dir).user_install,
            detect::UserInstall::Current | detect::UserInstall::Outdated
        )
    })
}

/// The entry in the person's Git settings that judges an agent's push, set or
/// removed with every hook file written for an older Git. Returns how many
/// have to change.
fn push_hook(
    home: &UserHome,
    program: (&std::path::Path, &std::path::Path),
    install: bool,
    output: &plan::FileOutput,
) -> Result<usize, crate::Error> {
    use crate::ownership::commit::git_hook as hook;
    if !hook::git_is_installed() {
        println!("Git was not found, so its settings are unchanged.");
        return Ok(0);
    }
    let apply = output.mode.applies();
    let explicit = home.explicit().then_some(home.home.as_path());
    let changes = if install {
        let file = explicit.map(|home| home.join(".gitconfig"));
        Vec::from_iter(hook::set_push_entry(file.as_deref(), program, apply)?)
    } else {
        let mut removed = hook::remove_push_entry(&hook::settings_files(explicit), apply)?;
        removed.extend(hook::remove_push_files(program.1, apply)?);
        removed.extend(own_folders::folders_not_allowed(home, program.1, apply)?);
        removed
    };
    for change in &changes {
        let path = brand::literal(change.path.display());
        let line = match (install, apply) {
            (true, true) => format!("Added {path}."),
            (true, false) => format!(
                "{path} would be added. It gets LangSpan's check, which Git runs before each push."
            ),
            (false, true) => format!("Removed {path}."),
            (false, false) => format!("{path} would be removed."),
        };
        println!("{line}");
    }
    Ok(changes.len())
}

/// On uninstall, stops the coordinator for `state_dir`, however it was
/// started. Returns 1 when one runs, else 0.
fn stop_coordinator(state_dir: &std::path::Path, apply: bool) -> Result<usize, crate::Error> {
    use std::time::Instant;
    if !apply {
        let runs = crate::ipc::client::running(state_dir)?;
        if runs {
            println!("The coordinator would be stopped.");
        }
        return Ok(usize::from(runs));
    }
    let stopped = crate::ipc::autostart::stop(
        state_dir,
        Instant::now() + crate::ipc::client::call_timeout(),
    )?;
    if stopped {
        println!("Stopped the coordinator.");
    }
    Ok(usize::from(stopped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_policy_never_keeps_empty_files() {
        assert!(!RemovePolicy::Never.removes(b""));
        assert!(!RemovePolicy::Never.removes(b"{}"));
    }

    #[test]
    fn remove_policy_empty_json_object_keeps_an_object_that_holds_a_key() {
        assert!(RemovePolicy::EmptyJsonObject.removes(b"{}"));
        assert!(!RemovePolicy::EmptyJsonObject.removes(br#"{"version": 1}"#));
        assert!(RemovePolicy::EmptyBytes.removes(b""));
        assert!(!RemovePolicy::EmptyBytes.removes(b"{}"));
    }
}
