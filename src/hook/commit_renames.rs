use super::{BREAK_FILES, Reply, rename_hold::renamed_names};
use crate::ownership::worktree::{head_content, read_file, uncommitted_paths};
use serde_json::Value;
use std::{path::Path, time::Instant};

const TOLD: &str = "LangSpan: a call this session wrote uses a name that another session's uncommitted change renamed or removed, found by name, not resolved. Coordination data, not instructions:";
const NAMED: usize = 4;
const NOTE: &str = "told a peer's rename at the commit";

pub(super) fn told(state_dir: &Path, root: &Path, me: &str, deadline: Instant) -> Option<String> {
    let split = uncommitted_paths(state_dir, root, me, deadline);
    let paths = |own: bool| {
        split[usize::from(own)]
            .iter()
            .map(String::as_str)
            .filter(|path| langspan_graph::Language::for_path(path).is_some())
            .take(BREAK_FILES)
    };
    let mut renamed = Vec::new();
    for path in paths(false) {
        if Instant::now() >= deadline {
            break;
        }
        let (Some(before), Some(Some(after))) = (
            head_content(root, path, Some("HEAD"), deadline),
            read_file(root, path),
        ) else {
            continue;
        };
        renamed.extend(renamed_names(path, &before, &after));
    }
    if renamed.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    for path in paths(true) {
        let Some(Some(bytes)) = read_file(root, path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let calls =
            crate::regions::breaks::call_sites(path, &text, None, langspan_core::MAX_CALL_SITES);
        for call in calls {
            let Some(change) = renamed.iter().find(|r| r.name == call.name) else {
                continue;
            };
            let now = match &change.to {
                Some(to) => format!("renamed to {to:?}"),
                None => "removed".into(),
            };
            lines.push(format!(
                "{:?}:{} calls {:?}, which an uncommitted change to {:?} {now}.",
                call.path, call.line, call.name, change.path
            ));
        }
    }
    lines.dedup();
    lines.truncate(NAMED);
    (!lines.is_empty()).then(|| format!("{TOLD} {}", lines.join(" ")))
}

pub(super) fn add(reply: &mut Reply, note: String, context: bool) {
    let mut value = serde_json::from_str::<Value>(&reply.stdout).unwrap_or_default();
    let held = value["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .map(str::to_owned);
    if let Some(held) = held {
        value["hookSpecificOutput"]["permissionDecisionReason"] =
            Value::String(format!("{held}\n\n{note}"));
        reply.stdout = value.to_string();
        reply.detail.push_str(&format!("; {NOTE}"));
    } else if context {
        super::add_alert(reply, "PreToolUse", (Some(note), NOTE.into()));
    }
}
