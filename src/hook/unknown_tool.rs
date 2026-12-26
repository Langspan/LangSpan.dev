use super::{Config, Reply, admit::add_alert, held_once};
use std::{collections::BTreeSet, fs, io, path::Path};

fn langspan_tool(tool: &str) -> bool {
    tool.strip_prefix("mcp__langspan__")
        .is_some_and(|name| crate::hosts::tool_names::TOOL_NAMES.contains(&name))
}

pub fn told(mut reply: Reply, event: &io::Result<Vec<u8>>, config: &Config) -> Reply {
    let bytes = event.as_deref().unwrap_or_default();
    let changes_files = match reply.coverage {
        "not_read" => true,
        "unknown_tool" => false,
        _ => return reply,
    };
    let event: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    let text = |at| event.pointer(at).and_then(|value| value.as_str());
    let tool = text("/tool_name").or(text("/toolCall/name"));
    if !changes_files && tool.is_some_and(langspan_tool) {
        reply.coverage = "unsupported";
        reply.detail = "a LangSpan tool changes no file".into();
        return reply;
    }
    let tool = crate::text::clean(tool.unwrap_or("?"), 80);
    let session = ["/session_id", "/conversationId", "/agent_id"].map(text);
    let dir = config.state_dir.join("unknown-tools");
    let key = format!("{tool} {session:?}");
    let new = |_: &&str| changes_files || held_once::unheld(&dir, &key, "");
    if let Some(name) = text("/hook_event_name").filter(new) {
        let said = format!(
            "LangSpan could not read this {tool} call, so this change was not checked: read the file again before you write it."
        );
        add_alert(&mut reply, name, (Some(said), "told the agent".into()));
    }
    let _ = held_once::mark(&dir, &[key], &tool);
    reply
}

pub fn finding(state_dir: &Path) -> Option<(bool, String)> {
    let dir = state_dir.join("unknown-tools");
    super::wait::prune(&dir);
    let marks = fs::read_dir(dir).ok()?.flatten();
    let marks: Vec<_> = marks
        .map(|mark| fs::read_to_string(mark.path()))
        .filter(|name| !name.as_deref().is_ok_and(langspan_tool))
        .collect();
    let tools: BTreeSet<_> = marks.iter().flatten().map(String::as_str).collect();
    let tools = Vec::from_iter(tools).join(", ");
    (!marks.is_empty()).then(|| (false, format!("Calls LangSpan could not read were not checked, {} in the last day (each session and tool counts once): {tools}. Update LangSpan, or report the names.", marks.len())))
}
