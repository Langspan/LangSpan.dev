//! Presentation of the changes planned by `setup`.
use super::brand::literal;
use super::{FilePlan, Mode, Planned, ServicePlan};
use crate::install::{self as hooks, Vendor};
use std::path::{Path, PathBuf};

pub(super) fn hook_file<'a>(
    (path, holds): (PathBuf, &'static str),
    remove: super::RemovePolicy,
    plan: impl Fn(
        Option<serde_json::Value>,
    ) -> Result<(serde_json::Value, Option<String>), crate::Error>
    + 'a,
) -> Result<(FilePlan<'a>, Option<String>), crate::Error> {
    let original = crate::fs::settings_file::read_bytes(&path)?;
    let existing = hooks::parse_json(&path, original.as_deref())?;
    let (planned, note) = plan(existing.clone()).map_err(|e| format!("{}: {e}", path.display()))?;
    let target = path.clone();
    let uninstall = remove == super::RemovePolicy::EmptyJsonObject;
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
            holds,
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
        matches!(self, Self::Apply | Self::ApplyInSetup)
    }

    fn brief(self) -> bool {
        matches!(self, Self::Brief | Self::List)
    }
}

const SKILL: &str = "instructions for the agent on working with LangSpan";

pub(super) struct FileOutput {
    pub(super) mode: Mode,
    pub(super) lines: std::cell::RefCell<Vec<String>>,
}

impl FileOutput {
    pub(super) fn new(mode: Mode) -> Self {
        let lines = Default::default();
        Self { mode, lines }
    }

    pub(super) fn say(&self, line: String) {
        if self.mode != Mode::List {
            println!("{line}");
        }
        self.lines.borrow_mut().push(line);
    }

    fn unchanged(&self, path: &Path) {
        if self.mode == Mode::List {
            return;
        }
        println!(
            "{} already matches; nothing to change.",
            literal(path.display())
        );
    }

    fn applied(&self, path: &Path, removed: bool) {
        let action = if removed { "Removed" } else { "Wrote" };
        println!("{action} {}.", literal(path.display()));
    }

    fn file(&self, path: &Path, exists: bool, removed: bool, holds: &str) {
        let action = match (removed, exists) {
            (true, _) => "removed",
            (false, true) => "changed",
            (false, false) => "created",
        };
        let what = if removed {
            String::new()
        } else {
            format!(" It gets {holds}.")
        };
        self.say(format!(
            "{} would be {action}.{what}",
            literal(path.display())
        ));
    }

    pub(super) fn host_files(
        &self,
        plans: &[FilePlan<'_>],
        install: bool,
    ) -> Result<Vec<PathBuf>, crate::Error> {
        let mut changed = Vec::new();
        for entry in plans {
            let FilePlan {
                path,
                holds,
                planned: plan,
                original,
                replan,
                remove,
            } = entry;
            let planned_bytes = match plan {
                Planned::Json(_, planned, _) => hooks::json_bytes(planned)?,
                Planned::Text(_, planned, _) => planned.clone().into_bytes(),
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
                Planned::Text(existing, planned, shown) => (
                    existing.as_deref() == Some(planned.as_str())
                        || (existing.is_none() && !install),
                    shown
                        .clone()
                        .unwrap_or_else(|| planned.trim_end().to_owned()),
                ),
            };
            if unchanged && !removed {
                self.unchanged(path);
                continue;
            }
            changed.push(path.clone());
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
                self.file(path, original.is_some(), removed, holds);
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
                let removed = plan.planned.is_none();
                self.file(&plan.path, plan.original.is_some(), removed, SKILL);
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
                let removed = plan.planned.is_none();
                self.file(&plan.path, plan.original.is_some(), removed, SKILL);
            } else if !self.mode.applies() {
                println!("{}", plan.shown(self.mode == Mode::Plan));
            } else if plan.apply(skill)? {
                self.applied(&plan.path, plan.planned.is_none());
            }
        }
        Ok(changed)
    }
}

pub(super) fn show_service(service: &ServicePlan, verbose: bool) {
    println!("Coordinator:\n  {}", service_line(service));
    if verbose && let ServicePlan::Install { text, existing, .. } = service {
        let changes = existing.as_deref() != Some(text.as_str());
        for line in text.lines().filter(|_| changes) {
            println!("    {line}");
        }
    }
}

pub(super) fn service_line(service: &ServicePlan) -> String {
    let (path, action) = match service {
        ServicePlan::None(reason) => {
            return format!(
                "No login service: {reason}. Hooks and `langspan mcp` start the coordinator when they find none, and setup starts one now."
            );
        }
        ServicePlan::Unchanged(path) => {
            return format!(
                "Login service {} is installed and running; nothing to change.",
                path.display()
            );
        }
        ServicePlan::Install {
            path,
            text,
            existing,
            ..
        } => match existing {
            Some(existing) if existing == text => {
                return format!(
                    "Start login service {}, which is installed but not running.",
                    path.display()
                );
            }
            Some(_) => (path, "Replace"),
            None => (path, "Write"),
        },
    };
    format!(
        "{action} {} and start it, so the coordinator runs at every login.",
        path.display()
    )
}

pub(super) fn show_start(outcome: crate::ipc::autostart::Outcome, state_dir: &Path) {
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
