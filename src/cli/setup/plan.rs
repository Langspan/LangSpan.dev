use super::{FilePlan, Mode, Planned};
use crate::git::agents::{CODEX_FOLDERS, FOLDERS};
use crate::install::{self as hooks, Vendor};
use crate::ownership::own_folder::is_off_everywhere;
use crate::text::literal;
use std::path::{Path, PathBuf};

pub(super) fn hook_file<'a>(
    (path, tool): (PathBuf, &'static str),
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
            tool,
            holds: super::HOOKS,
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
        matches!(self, Self::Apply | Self::ApplyInSetup { .. })
    }

    /// Only `setup` asks for landing, and only a person's typed answer agrees to it.
    pub(super) fn lands(self) -> bool {
        matches!(
            self,
            Self::InSetup { lands: true, .. } | Self::ApplyInSetup { lands: true }
        )
    }

    fn brief(self) -> bool {
        matches!(self, Self::InSetup { verbose: false, .. })
    }
}

pub(super) fn show_landing(state_dir: &Path, vendors: &[Vendor], mode: Mode, agreed: bool) {
    println!("Landing:");
    if !mode.lands() && !agreed {
        println!(
            "  Not switched on: only you can agree to it. Run `langspan setup` in a terminal of your own, without --yes, and answer there."
        );
    } else if is_off_everywhere(state_dir) {
        println!(
            "  Off on this whole machine, as you chose. `langspan line on everywhere` turns it on."
        );
    } else {
        println!(
            "  Agents work in folders of their own. What they commit goes into one line, is checked together, and is pushed to the main branch when it passes."
        );
        println!(
            "  To turn it off in a repository, run `langspan line off` there; `langspan line off everywhere` turns it off on this machine."
        );
    }
    if !mode.lands() {
        return;
    }
    for (vendor, tool, file, key, folders) in [
        (
            Vendor::ClaudeCode,
            "Claude Code",
            "settings.json",
            "permissions.additionalDirectories",
            FOLDERS,
        ),
        (
            Vendor::Codex,
            "Codex",
            "config.toml",
            "sandbox_workspace_write.writable_roots",
            CODEX_FOLDERS,
        ),
    ] {
        if vendors.contains(&vendor) {
            println!(
                "  So that {tool} may write in those folders, its {file} gets {} under {key}.",
                literal(state_dir.join(folders).display())
            );
        }
    }
}

const SKILL: &str = "instructions for the agent on working with LangSpan";

pub(super) struct FileOutput {
    pub(super) mode: Mode,
}

impl FileOutput {
    pub(super) fn new(mode: Mode) -> Self {
        Self { mode }
    }

    fn unchanged(&self, path: &Path) {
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
        println!("{} would be {action}.{what}", literal(path.display()));
    }

    pub(super) fn host_files(
        &self,
        plans: &[FilePlan<'_>],
        install: bool,
        missing: &mut super::Missing,
    ) -> Result<Vec<PathBuf>, crate::Error> {
        let mut changed = Vec::new();
        for entry in plans {
            let FilePlan {
                path,
                tool,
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
            if self.mode.applies() {
                let empty = |bytes: &[u8]| remove.removes(bytes);
                match hooks::write_or_remove_planned(path, original.as_deref(), &**replan, &empty) {
                    Ok(hooks::Applied::Written) => self.applied(path, false),
                    Ok(hooks::Applied::Removed) => self.applied(path, true),
                    Ok(hooks::Applied::Unchanged) => self.unchanged(path),
                    Err(error) => {
                        missing.file(tool, holds, &error);
                        continue;
                    }
                }
            } else if removed || self.mode.brief() {
                self.file(path, original.is_some(), removed, holds);
            } else {
                println!("{} would become:", path.display());
                println!("{text}");
            }
            changed.push(path.clone());
        }
        Ok(changed)
    }

    pub(super) fn skills(
        &self,
        skills: &[crate::cli::skill::FilePlan],
        install: bool,
        missing: &mut super::Missing,
    ) -> usize {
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
            } else if missing.skill(&plan.path, plan.apply()) {
                self.applied(&plan.path, plan.planned.is_none());
                if plan.planned.is_none() && plan.vendor == Vendor::ClaudeCode {
                    let _ = plan.path.ancestors().nth(2).map(std::fs::remove_dir);
                }
            }
        }
        changed
    }

    /// The task skills, beside the general skill: one line each (path
    /// and size) in a dry run, and each one's text in `setup --verbose`. Returns
    /// how many files change.
    pub(super) fn task_skills(
        &self,
        plans: &[crate::cli::task_skills::Plan],
        install: bool,
        missing: &mut super::Missing,
    ) -> usize {
        let mut changed = 0;
        for plan in plans {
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
                println!(
                    "{}",
                    plan.shown(matches!(self.mode, Mode::InSetup { verbose: true, .. }))
                );
            } else if missing.skill(&plan.path, plan.apply()) {
                self.applied(&plan.path, plan.planned.is_none());
            }
        }
        changed
    }
}

pub(super) fn started_by(state_dir: &Path) -> String {
    if crate::ipc::autostart::disabled() {
        return format!(
            "LANGSPAN_AUTOSTART is off: start `langspan daemon --state-dir {}` yourself.",
            crate::hosts::vendor::quote(&state_dir.to_string_lossy())
        );
    }
    "A hook or `langspan mcp` starts it when it finds none, and it ends when no agent needs it."
        .into()
}

pub(super) fn show_start(outcome: &crate::ipc::autostart::Outcome, state_dir: &Path) {
    use crate::ipc::autostart::{Outcome, why_the_last_start_ended};
    let log = crate::ipc::client::log_path(state_dir);
    let log = log.display();
    let ended =
        || why_the_last_start_ended(state_dir).unwrap_or_else(|| format!("read {log} for why"));
    let why = match outcome {
        Outcome::Running => return println!("A coordinator is already running."),
        Outcome::Started { pid, ready: true } => {
            return println!(
                "Started a coordinator in the background (process {pid}); it logs to {log}."
            );
        }
        Outcome::Skipped("disabled") => {
            return println!("No coordinator was started. {}", started_by(state_dir));
        }
        Outcome::Started { .. } => ended(),
        Outcome::Skipped("started_recently") => format!(
            "one was started less than 30 seconds ago and does not run now; try again in 30 seconds. {}",
            ended()
        ),
        Outcome::Skipped(reason) => reason.replace('_', " "),
        Outcome::Failed(error) => error.clone(),
    };
    println!(
        "No coordinator answers yet, so nothing is coordinated: {}",
        crate::text::literal(why)
    );
}
