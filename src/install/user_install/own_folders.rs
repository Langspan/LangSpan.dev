use super::detect::UserHome;
use crate::{
    hosts::vendor::Vendor,
    install::{self, change_json},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const ALLOWED: &str = "allowed";
const PERMISSIONS: &str = "permissions";
const MORE: &str = "additionalDirectories";

fn plan(settings: &mut Value, folders: &str, allowed: bool) -> Result<(), crate::Error> {
    let all = settings.as_object_mut().ok_or("not a JSON object")?;
    if !allowed && !all.contains_key(PERMISSIONS) {
        return Ok(());
    }
    let permissions = all.entry(PERMISSIONS).or_insert_with(|| json!({}));
    let permissions = permissions.as_object_mut();
    let permissions = permissions.ok_or("`permissions` is not a JSON object")?;
    if !allowed && !permissions.contains_key(MORE) {
        return Ok(());
    }
    let more = permissions.entry(MORE).or_insert_with(|| json!([]));
    let more = more.as_array_mut();
    let more = more.ok_or("`permissions.additionalDirectories` is not a list")?;
    let known = more.iter().position(|one| one == folders);
    match known {
        None if allowed => more.push(folders.into()),
        Some(at) if !allowed => {
            more.remove(at);
            if more.is_empty() {
                permissions.shift_remove(MORE);
            }
            if permissions.is_empty() {
                all.shift_remove(PERMISSIONS);
            }
        }
        _ => {}
    }
    Ok(())
}

fn claude_hooks_installed(home: &UserHome) -> bool {
    let settings = install::read(&home.files(Vendor::ClaudeCode).hooks);
    let settings = settings.ok().flatten().unwrap_or_default();
    let ours = |hook: &Value| {
        let program = install::parse_user_hook(Vendor::ClaudeCode, hook);
        let found = program.and_then(|hook| hook.executable.metadata().ok());
        found.is_some_and(|found| crate::fs::local::is_executable(&found))
    };
    !install::managed_hooks(&settings, ours).is_empty()
}

pub(crate) fn allow(
    home: &UserHome,
    folders: &Path,
    allowed: bool,
    apply: bool,
) -> Result<Option<PathBuf>, crate::Error> {
    if allowed && !claude_hooks_installed(home) {
        return Ok(None);
    }
    let file = home.files(Vendor::ClaudeCode).hooks;
    let folders = folders.to_str().ok_or("the state folder is not UTF-8")?;
    let plan = |settings: &mut Value| plan(settings, folders, allowed);
    Ok(change_json(&file, &plan, apply)?.then_some(file))
}

pub(crate) fn not_allowed(
    home: &UserHome,
    own: &Path,
    apply: bool,
) -> Result<Option<PathBuf>, crate::Error> {
    let noted = own.join(ALLOWED);
    let Ok(folders) = fs::read_to_string(&noted) else {
        return Ok(None);
    };
    let changed = allow(home, folders.as_ref(), false, apply)?;
    if apply {
        fs::remove_file(noted)?;
    }
    Ok(changed)
}
