//! Taking out what an earlier version wrote for a host LangSpan no longer
//! supports: the only thing it still does for one.

use super::{FilePlan, Mode, Planned, RemovePolicy, UserHome, plan, say::say};
use crate::install::{
    self, Retired,
    user_install::{StatusLineChoice, plan_claude, plan_status_line, retired},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Takes the retired hosts out of `uninstall --hosts LIST`, leaving the rest.
pub(super) fn named(hosts: &mut Option<String>) -> Vec<Retired> {
    let Some(list) = hosts else {
        return Vec::new();
    };
    let of = |name: &str| Retired::from_name(name.trim());
    let named = list.split(',').filter_map(of).collect();
    *list = list
        .split(',')
        .filter(|name| of(name).is_none())
        .collect::<Vec<_>>()
        .join(",");
    named
}

/// Refuses a `setup --hosts LIST` that names a removed host, before anything
/// is planned.
pub(super) fn refuse(hosts: Option<&String>) -> Result<(), crate::Error> {
    for name in hosts.into_iter().flat_map(|list| list.split(',')) {
        install::Vendor::named(name.trim())?;
    }
    Ok(())
}

/// The directory an earlier version installed `host`'s entries in.
fn dir(host: Retired, home: &UserHome) -> PathBuf {
    match host {
        Retired::Cursor => home.home.join(".cursor"),
        Retired::Hermes => home
            .env_path("HERMES_HOME")
            .unwrap_or_else(|| home.home.join(".hermes")),
    }
}

/// The user-level removals for the hosts `named`. When none are and
/// `every_host` is being uninstalled, those of each host whose entries use
/// this coordinator; one that cannot be read is noted, not an error, since
/// it may never have had LangSpan.
pub(super) fn user_files(
    home: &UserHome,
    state_dir: &Path,
    named: &[Retired],
    every_host: bool,
    notes: &mut Vec<String>,
) -> Result<Vec<FilePlan<'static>>, crate::Error> {
    let mut plans = Vec::new();
    for &host in named {
        let found = files(host, &dir(host, home))?;
        if found.is_empty() {
            notes.push(format!(
                "{} has no entries of LangSpan's; nothing to remove.",
                dir(host, home).display()
            ));
        }
        plans.extend(found);
    }
    if every_host {
        for host in Retired::ALL {
            let dir = dir(host, home);
            let found = retired::elsewhere(host, &dir, state_dir).and_then(|other| match other {
                true => Ok(Vec::new()),
                false => files(host, &dir),
            });
            match found {
                Ok(found) => plans.extend(found),
                Err(error) => notes.push(format!(
                    "Not checked for LangSpan's old {} entries: {error}",
                    host.name()
                )),
            }
        }
    }
    Ok(plans)
}

fn files(host: Retired, dir: &Path) -> Result<Vec<FilePlan<'static>>, crate::Error> {
    let found = match host {
        Retired::Hermes => vec![text(dir.join("config.yaml"), |text| {
            retired::without_hermes_block(text)
        })?],
        Retired::Cursor => {
            let mut found = cursor_files(dir)?;
            found.push(json(
                dir.join("cli-config.json"),
                RemovePolicy::Never,
                Some("  without \"statusLine\"\n(only this entry changes; the rest of the file is kept as it is and not shown)"),
                |value| Ok(plan_status_line(value, &StatusLineChoice::Off, "")?.0),
            )?);
            found
        }
    };
    Ok(found.into_iter().flatten().collect())
}

fn cursor_files(dir: &Path) -> Result<Vec<Option<FilePlan<'static>>>, crate::Error> {
    let empty = RemovePolicy::EmptyJsonObject;
    Ok(vec![
        json(dir.join("hooks.json"), empty, None, |value| {
            Ok(retired::without_cursor_hooks(value))
        })?,
        json(dir.join("mcp.json"), empty, None, |value| {
            plan_claude(value, None)
        })?,
    ])
}

/// The removal of LangSpan's part of a JSON file, if it has one. A dry run
/// shows `shown` in place of the whole file.
fn json(
    path: PathBuf,
    remove: RemovePolicy,
    shown: Option<&str>,
    without: fn(serde_json::Value) -> Result<serde_json::Value, String>,
) -> Result<Option<FilePlan<'static>>, crate::Error> {
    let (mut file, _) = plan::hook_file(path, remove, move |existing| {
        let existing = existing.unwrap_or_else(|| serde_json::json!({}));
        Ok((without(existing)?, None))
    })?;
    let Planned::Json(Some(now), planned, dry_run) = &mut file.planned else {
        return Ok(None);
    };
    *dry_run = shown.map(str::to_owned);
    Ok((now != planned).then_some(file))
}

/// The same for a text file.
fn text(
    path: PathBuf,
    without: fn(&str) -> Result<String, crate::Error>,
) -> Result<Option<FilePlan<'static>>, crate::Error> {
    let original = crate::fs::settings_file::read_bytes(&path)?;
    let target = path.clone();
    let plan = move |now: Option<&[u8]>| -> Result<(Option<String>, String), crate::Error> {
        let existing = install::parse_text(&target, now)?;
        let planned = without(existing.as_deref().unwrap_or_default())
            .map_err(|e| format!("{}: {e}", target.display()))?;
        Ok((existing, planned))
    };
    let (existing, planned) = plan(original.as_deref())?;
    if existing.as_deref().unwrap_or_default() == planned {
        return Ok(None);
    }
    Ok(Some(FilePlan {
        path,
        planned: Planned::Text(existing, planned, None),
        original,
        replan: Box::new(move |now| Ok(plan(now)?.1.into_bytes())),
        remove: RemovePolicy::EmptyBytes,
    }))
}

/// `hooks remove cursor --root DIR`: the hooks, the MCP server and the
/// skill's rule an earlier version wrote in a project.
pub fn remove_project(
    host: Retired,
    options: &mut BTreeMap<String, String>,
    apply: bool,
) -> Result<u8, crate::Error> {
    if host == Retired::Hermes {
        return Err(host.removed().into());
    }
    let root = options.remove("--root").ok_or("--root DIR is required")?;
    super::no_unused_options(options)?;
    let dir = Path::new(&root).join(".cursor");
    let mut plans = cursor_files(&dir)?;
    plans.push(text(dir.join("rules/langspan.mdc"), |rule| {
        let ours = crate::cli::skill::is_ours(rule);
        Ok(if ours { String::new() } else { rule.into() })
    })?);
    let plans: Vec<FilePlan> = plans.into_iter().flatten().collect();
    if plans.is_empty() {
        say(format!(
            "{} has no entries of LangSpan's; nothing to remove.",
            dir.display()
        ));
        return Ok(0);
    }
    let mode = if apply { Mode::Apply } else { Mode::DryRun };
    plan::FileOutput { mode }.host_files(&plans, false)?;
    if !apply {
        say("Dry run; nothing was written. Run the same command with --apply to write it.");
    }
    Ok(0)
}
