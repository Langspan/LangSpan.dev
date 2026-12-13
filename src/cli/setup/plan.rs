//! Presentation of the changes approved by `setup` and the interactive guide.
use super::brand::literal;
use super::{FilePlan, Mode, Planned, ServicePlan, UserHome};
use crate::install::{self as hooks, Vendor};
use std::path::Path;

/// Read the hook file once for the preview and replan against current bytes at apply.
pub(super) fn hook_file<'a>(
    path: std::path::PathBuf,
    remove: super::RemovePolicy,
    plan: impl Fn(Option<serde_json::Value>) -> Result<(serde_json::Value, Option<String>), String> + 'a,
) -> Result<(FilePlan<'a>, Option<String>), crate::Error> {
    let original = crate::fs::settings_file::read_bytes(&path)?;
    let existing = hooks::parse_json(&path, original.as_deref())?;
    let (planned, note) = plan(existing.clone()).map_err(|e| format!("{}: {e}", path.display()))?;
    let target = path.clone();
    let uninstall = matches!(remove, super::RemovePolicy::VendorHooks(_));
    let replan = move |now: Option<&[u8]>| {
        let existing = hooks::parse_json(&target, now)?;
        if existing.is_none() && uninstall {
            return Err(format!(
                "{} was removed meanwhile; nothing to remove",
                target.display()
            )
            .into());
        }
        let (planned, _) = plan(existing).map_err(|e| format!("{}: {e}", target.display()))?;
        hooks::json_bytes(&planned)
    };
    Ok((
        FilePlan {
            path,
            planned: Planned::Json(existing, planned, None),
            original,
            replan: Box::new(replan),
            remove,
        },
        note,
    ))
}

impl Mode {
    pub(super) fn applies(self) -> bool {
        matches!(self, Self::Apply | Self::ApplyInSetup | Self::GuideApply)
    }

    pub(super) fn guided(self) -> bool {
        matches!(self, Self::GuidePreview | Self::GuideApply)
    }

    fn brief(self) -> bool {
        matches!(self, Self::GuidePreview | Self::Brief)
    }
}

fn short_path(path: &Path, home: &UserHome) -> String {
    if home.explicit() && std::env::var_os("HOME").as_deref() != Some(home.home.as_os_str()) {
        return literal(path.display());
    }
    let path = path
        .strip_prefix(&home.home)
        .map(|relative| Path::new("~").join(relative))
        .unwrap_or_else(|_| path.to_owned());
    literal(path.display())
}

pub(super) struct FileOutput<'a> {
    pub(super) mode: Mode,
    pub(super) home: &'a UserHome,
}

impl FileOutput<'_> {
    fn unchanged(&self, path: &Path) {
        if !self.mode.guided() {
            println!(
                "{} already matches; nothing to change.",
                literal(path.display())
            );
        }
    }

    fn applied(&self, path: &Path, removed: bool) {
        if !self.mode.guided() {
            let action = if removed { "Removed" } else { "Wrote" };
            println!("{action} {}.", literal(path.display()));
        }
    }

    fn file(&self, path: &Path, exists: bool, removed: bool) {
        let (classic, action) = match (removed, exists) {
            (true, _) => ("removed", "Remove"),
            (false, true) => ("changed", "Update"),
            (false, false) => ("created", "Create"),
        };
        if self.mode.guided() {
            println!(
                "  {}  {}",
                super::brand::action(action),
                short_path(path, self.home)
            );
        } else {
            println!("{} would be {classic}.", literal(path.display()));
        }
    }

    pub(super) fn host_files(
        &self,
        plans: &[FilePlan<'_>],
        install: bool,
    ) -> Result<usize, crate::Error> {
        let mut changed = 0;
        for entry in plans {
            let FilePlan {
                path,
                planned: plan,
                original,
                replan,
                remove,
            } = entry;
            let planned_bytes = match plan {
                Planned::Json(_, planned, _) => hooks::json_bytes(planned)?,
                Planned::Text(_, planned) => planned.clone().into_bytes(),
            };
            let removed = original.is_some() && remove.removes(&planned_bytes);
            let (unchanged, text) = match plan {
                Planned::Json(existing, planned, shown) => (
                    existing.as_ref() == Some(planned) || (existing.is_none() && !install),
                    match shown {
                        Some(shown) => shown.clone(),
                        None => serde_json::to_string_pretty(planned)?,
                    },
                ),
                Planned::Text(existing, planned) => (
                    existing.as_deref() == Some(planned.as_str())
                        || (existing.is_none() && !install),
                    planned.trim_end().to_owned(),
                ),
            };
            if unchanged && !removed {
                self.unchanged(path);
                continue;
            }
            changed += 1;
            if self.mode.applies() {
                let empty = |bytes: &[u8]| remove.removes(bytes);
                let result =
                    hooks::write_or_remove_planned(path, original.as_deref(), &**replan, &empty)?;
                match result {
                    hooks::Applied::Written => self.applied(path, false),
                    hooks::Applied::Removed => self.applied(path, true),
                    hooks::Applied::Unchanged => self.unchanged(path),
                }
            } else if removed || self.mode.brief() {
                self.file(path, original.is_some(), removed);
            } else {
                println!("{} would become:", path.display());
                println!("{text}");
            }
        }
        Ok(changed)
    }

    pub(super) fn skills(
        &self,
        skills: &[crate::cli::skill::FilePlan],
        install: bool,
    ) -> Result<usize, crate::Error> {
        let mut changed = 0;
        let mut shown: Option<&std::path::Path> = None;
        for plan in skills {
            if plan.unchanged() {
                if install {
                    self.unchanged(&plan.path);
                }
                continue;
            }
            changed += 1;
            if self.mode.brief() {
                self.file(&plan.path, plan.original.is_some(), plan.planned.is_none());
            } else if !self.mode.applies() {
                match shown {
                    Some(first) if plan.planned.is_some() => println!(
                        "{} would get the same skill text as {}.",
                        plan.path.display(),
                        first.display()
                    ),
                    _ => {
                        println!("{}", plan.shown());
                        if install && plan.planned.is_some() {
                            shown = Some(&plan.path);
                        }
                    }
                }
            } else if plan.apply()? {
                self.applied(&plan.path, plan.planned.is_none());
                if plan.planned.is_none() && plan.vendor == Vendor::ClaudeCode {
                    let _ = plan.path.ancestors().nth(2).map(std::fs::remove_dir);
                }
            } else {
                self.unchanged(&plan.path);
            }
        }
        Ok(changed)
    }

    /// Claude Code's task skills, beside the general skill: one line each (path
    /// and size) in a dry run, and each one's text in `setup --verbose`. Returns
    /// how many files change.
    pub(super) fn task_skills(
        &self,
        plans: &[(
            &crate::cli::task_skills::TaskSkill,
            crate::cli::task_skills::Plan,
        )],
        install: bool,
    ) -> Result<usize, crate::Error> {
        if self.mode == Mode::GuidePreview {
            let changed = plans.iter().filter(|(_, plan)| !plan.unchanged()).count();
            if changed > 0 {
                println!("  Install or update {changed} Claude Code task skill files");
            }
            return Ok(changed);
        }
        let mut changed = 0;
        for (skill, plan) in plans {
            if plan.unchanged() {
                if install {
                    self.unchanged(&plan.path);
                }
                continue;
            }
            changed += 1;
            if self.mode.brief() {
                self.file(&plan.path, plan.original.is_some(), plan.planned.is_none());
            } else if !self.mode.applies() {
                println!("{}", plan.shown(self.mode == Mode::Plan));
            } else if plan.apply(skill)? {
                self.applied(&plan.path, plan.planned.is_none());
            }
        }
        Ok(changed)
    }
}

pub(super) fn guided_service(service: &ServicePlan, home: &UserHome, state: &Path, files: usize) {
    if files == 0 {
        println!("  No agent files need changes.");
    }
    println!("\n  State         {}", short_path(state, home));
    match service {
        ServicePlan::None(_) if crate::ipc::autostart::disabled() => {
            println!("  Coordinator   Manual start (autostart is off)");
        }
        ServicePlan::None(_) => println!("  Coordinator   Start on demand (no login service)"),
        ServicePlan::Unchanged(_) => println!("  Coordinator   Login service is running"),
        ServicePlan::Install {
            path,
            text,
            existing,
            ..
        } => {
            let action = if existing.as_deref() == Some(text) {
                "Start"
            } else if existing.is_some() {
                "Update and start"
            } else {
                "Create and start"
            };
            println!("  Coordinator   {action} login service");
            println!("    {}", short_path(path, home));
        }
    }
}

pub(super) fn show_service(service: &ServicePlan, verbose: bool) {
    println!("Coordinator:");
    match service {
        ServicePlan::None(reason) => println!(
            "  No login service: {reason}. Hooks and `langspan mcp` start the coordinator when they find none, and setup starts one now."
        ),
        ServicePlan::Unchanged(path) => {
            println!(
                "  Login service {} is installed and running; nothing to change.",
                path.display()
            )
        }
        ServicePlan::Install {
            path,
            text,
            existing,
            ..
        } => {
            if existing.as_deref() == Some(text.as_str()) {
                println!(
                    "  Start login service {}, which is installed but not running.",
                    path.display()
                );
            } else {
                println!(
                    "  {} {} and start it, so the coordinator runs at every login{}",
                    if existing.is_some() {
                        "Replace"
                    } else {
                        "Write"
                    },
                    path.display(),
                    if verbose { ":" } else { "." }
                );
                if verbose {
                    for line in text.lines() {
                        println!("    {line}");
                    }
                }
            }
        }
    }
}

pub(super) fn show_start(outcome: crate::ipc::autostart::Outcome, state_dir: &Path, guided: bool) {
    use crate::ipc::autostart::Outcome;
    if guided {
        match outcome {
            Outcome::Running | Outcome::Started { ready: true, .. } => {
                println!("Coordinator is running.")
            }
            Outcome::Started { ready: false, .. } => {
                println!("Coordinator has not accepted a connection yet.");
            }
            Outcome::Skipped("disabled") => {
                println!("Autostart is off. Start the coordinator with langspan daemon.")
            }
            Outcome::Skipped(reason) => {
                println!("Coordinator startup skipped ({}).", literal(reason))
            }
            Outcome::Failed(error) => println!("Coordinator could not start: {}.", literal(error)),
        }
        return;
    }
    match outcome {
        crate::ipc::autostart::Outcome::Running => {
            println!("A coordinator is already running.")
        }
        crate::ipc::autostart::Outcome::Started { pid, ready: true } => println!(
            "Started a coordinator in the background (process {pid}); it logs to {}.",
            crate::ipc::client::log_path(state_dir).display()
        ),
        crate::ipc::autostart::Outcome::Started { pid, ready: false } => println!(
            "Started a coordinator (process {pid}), but it did not accept connections within 5 seconds; read {} for why.",
            crate::ipc::client::log_path(state_dir).display()
        ),
        crate::ipc::autostart::Outcome::Skipped(reason) => {
            println!("No coordinator was started ({reason}).")
        }
        crate::ipc::autostart::Outcome::Failed(error) => {
            println!("No coordinator was started: {error}.")
        }
    }
}
