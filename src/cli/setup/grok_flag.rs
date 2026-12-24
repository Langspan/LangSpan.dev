use std::collections::BTreeMap;
use std::path::Path;

use super::{FilePlan, RemovePolicy};
use crate::install::{UserRegistration, Vendor};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Default,
    Yes,
    No,
}

pub(super) fn take(options: &mut BTreeMap<String, String>) -> Result<Choice, crate::Error> {
    match options.remove("--grok").as_deref() {
        None => Ok(Choice::Default),
        Some("yes") => Ok(Choice::Yes),
        Some("no") => Ok(Choice::No),
        Some(other) => Err(format!("--grok takes yes or no, not {other:?}").into()),
    }
}

pub(super) fn beside_claude(choice: Choice) -> bool {
    choice != Choice::No
}

pub(super) fn with_every_host(every_host: bool, choice: Choice) -> Choice {
    match (every_host, choice) {
        (true, Choice::Default) => Choice::Yes,
        _ => choice,
    }
}

pub(super) fn allows_empty(choice: Choice) -> bool {
    matches!(choice, Choice::Yes)
}

pub(super) fn require_home(choice: Choice, grok_home: Option<&Path>) -> Result<(), crate::Error> {
    if choice == Choice::Yes && grok_home.is_none() {
        Err("Grok Build has no home directory yet. Start it once, then try again.".into())
    } else {
        Ok(())
    }
}

pub(super) fn standalone<'a>(
    install: bool,
    choice: Choice,
    vendors: &[Vendor],
    grok_home: Option<&Path>,
    registration: Option<&'a UserRegistration>,
) -> Result<Option<(FilePlan<'a>, Option<String>)>, crate::Error> {
    if choice != Choice::Yes || vendors.contains(&Vendor::ClaudeCode) {
        return Ok(None);
    }
    let Some(dir) = grok_home else {
        return Ok(None);
    };
    Ok(Some(super::plan::hook_file(
        (crate::install::grok::hooks_path(dir), super::HOOKS),
        if install {
            RemovePolicy::Never
        } else {
            RemovePolicy::EmptyJsonObject
        },
        move |existing| Ok((crate::install::grok::plan(existing, registration)?, None)),
    )?))
}
