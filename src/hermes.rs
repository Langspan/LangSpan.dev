//! The Hermes agent's shell-hook adapter: `pre_tool_call` admission,
//! `post_tool_call` observation, a briefing at each turn's `pre_llm_call`
//! and the end at `on_session_finalize`
//! ([ADR 0053](../docs/adr/0053-hermes-agent-adapter.md)).
//!
//! Built from the documentation and source of hermes-agent v0.23.5, read
//! 28 November 2026, and checked against a real run of that version, whose
//! events are in `fixtures/hermes-0.23.5`. The host gives every hook its
//! gateway process's directory as `cwd`, not the session's, so a session
//! working elsewhere is placed in the wrong workspace (ADR 0053).
//!
//! It answers a refusal, `{"decision":"block","reason":R}`, on
//! `pre_tool_call` and context, `{"context":C}`, on `pre_llm_call`. Every
//! other outcome prints nothing, which the host reads as no directive. It
//! never answers `approve` or `modify` and never exits 2.

use crate::antigravity::{context, joined};
use crate::cursor::host_id;
use crate::hook::{self, BRIEFING_LIMIT, Operation};
use crate::hosts::port::{Config, LifecycleKind, Phase, Reply};
use crate::ids::file_key;
use crate::input::MAX_EVENT_BYTES;
use crate::regions::{Edit, Replacement};
use langspan_core::ToolResult;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::Read, time::Instant};

use crate::hosts::HERMES_SOURCE as SOURCE;

mod state;

#[derive(Debug, Deserialize)]
struct HostEvent {
    hook_event_name: String,
    tool_name: Option<String>,
    tool_input: Option<Value>,
    session_id: Option<String>,
    /// The host process's directory: the gateway's, not the session's.
    cwd: Option<String>,
    /// Every other keyword argument of the event.
    #[serde(default)]
    extra: Option<Extra>,
}

#[derive(Debug, Default, Deserialize)]
struct Extra {
    /// Shared by a tool call's two events; `""` when the host has none.
    tool_call_id: Option<String>,
    /// After a tool call: `ok`, `error`, or `blocked` when a hook refused it.
    status: Option<String>,
    is_first_turn: Option<bool>,
    /// A string, or a multimodal turn's list of parts.
    user_message: Option<Value>,
    turn_id: Option<String>,
}

impl HostEvent {
    fn directory(&self) -> Option<&str> {
        self.cwd.as_deref().filter(|cwd| !cwd.is_empty())
    }
}

pub fn run_until(input: impl Read, config: &Config, deadline: Instant) -> Reply {
    let started = Instant::now();
    let mut bytes = Vec::new();
    if let Err(error) = input.take(MAX_EVENT_BYTES + 1).read_to_end(&mut bytes) {
        return Reply::none("unknown", format!("could not read Hermes event: {error}"));
    }
    if bytes.len() as u64 > MAX_EVENT_BYTES {
        return Reply::none("unsupported", "Hermes event exceeds 8 MiB");
    }
    let event: HostEvent = match serde_json::from_slice(&bytes) {
        Ok(event) => event,
        Err(_) => return Reply::none("unknown", "malformed Hermes hook JSON"),
    };
    let turn = event.hook_event_name == "pre_llm_call";
    let reply = translate(dispatch(event, config, deadline), turn);
    Reply {
        detail: format!("{} ({} ms)", reply.detail, started.elapsed().as_millis()),
        ..reply
    }
}

fn dispatch(mut event: HostEvent, config: &Config, deadline: Instant) -> Reply {
    let Some(session) = event
        .session_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .and_then(host_id)
    else {
        return Reply::none(
            "unsupported",
            "Hermes event lacks a usable session identity",
        );
    };
    // The event's own `cwd` is the gateway's directory; the session's is in
    // the profile's `state.db`. Without it there is no workspace to decide in.
    match state::session_directory(event.session_id.as_deref().unwrap_or_default()) {
        Ok(directory) => event.cwd = Some(directory),
        Err(detail) => {
            return Reply::none(
                "unsupported",
                format!("{detail}; the Hermes session's directory is unknown, so no decision"),
            );
        }
    }
    let extra = event.extra.as_ref();
    let phase = match event.hook_event_name.as_str() {
        "pre_llm_call" => return turn(&event, &session, config, deadline),
        "on_session_finalize" => {
            return hook::lifecycle_parsed(
                SOURCE,
                &session,
                LifecycleKind::End,
                ("on_session_finalize", None),
                event.directory(),
                config,
                deadline,
            );
        }
        "pre_tool_call" => Phase::Pre,
        "post_tool_call" => Phase::Post(match extra.and_then(|extra| extra.status.as_deref()) {
            None | Some("ok") => ToolResult::Succeeded,
            Some(_) => ToolResult::Failed,
        }),
        _ => return Reply::none("unsupported", "unsupported Hermes hook event"),
    };
    let Some(call) = extra
        .and_then(|extra| extra.tool_call_id.as_deref())
        .filter(|id| !id.is_empty())
        .and_then(host_id)
    else {
        return Reply::none(
            "unsupported",
            "missing Hermes tool-call identity; no ID generated",
        );
    };
    let config = match hook::resolve_workspace(config, event.directory(), deadline) {
        Ok(config) => config,
        Err(reply) => return reply,
    };
    let Some(input) = event.tool_input.as_ref() else {
        return Reply::none("unsupported", "Hermes tool input missing");
    };
    let text = |name: &str| input.get(name).and_then(Value::as_str);
    let tool = event.tool_name.as_deref().unwrap_or_default();
    match (tool, phase) {
        ("terminal", phase) => {
            let Some(command) = text("command") else {
                return Reply::none("unsupported", "Hermes terminal input has no command");
            };
            let operation = hook::shell_operation(
                SOURCE,
                &session,
                None,
                &call,
                command,
                text("workdir")
                    .filter(|dir| !dir.is_empty())
                    .or(event.directory()),
                matches!(phase, Phase::Pre),
                input.get("background").and_then(Value::as_bool) == Some(true),
                &config.root,
                // The host reads no context on a tool event.
                false,
                false,
            );
            hook::execute(operation, &config, deadline)
        }
        ("search_files", Phase::Post(ToolResult::Succeeded)) => hook::search(
            SOURCE,
            &session,
            None,
            &call,
            hook::search_inputs(Some(input)),
            event.directory(),
            &config,
            deadline,
        ),
        ("read_file", Phase::Post(ToolResult::Succeeded)) => write(
            &event,
            &session,
            &call,
            tool,
            input,
            Phase::Read,
            &config,
            deadline,
        ),
        ("read_file" | "search_files", _) => {
            Reply::none("unsupported", "only a completed read or search is recorded")
        }
        ("write_file" | "patch", phase) => write(
            &event, &session, &call, tool, input, phase, &config, deadline,
        ),
        _ => Reply::none(
            "unsupported",
            "supported Hermes tools are write_file, patch, terminal, read_file and search_files",
        ),
    }
}

/// A `write_file`, a `patch` or a completed `read_file`: the files it names
/// and, for a write, what it changes in each.
#[allow(clippy::too_many_arguments)]
fn write(
    event: &HostEvent,
    session: &str,
    call: &str,
    tool: &str,
    input: &Value,
    phase: Phase,
    config: &Config,
    deadline: Instant,
) -> Reply {
    let key = |path: &str| file_key(&config.root, event.directory(), path);
    let text = |name: &str| input.get(name).and_then(Value::as_str);
    let (paths, edits) = if tool == "patch" && text("mode") == Some("patch") {
        // A V4A patch, Codex's grammar; a file that cannot be keyed is
        // held whole.
        let Some(patch) = text("patch") else {
            return Reply::none("unsupported", "Hermes patch input has no patch");
        };
        let paths = match crate::codex::patch_paths(patch) {
            Ok(paths) => paths,
            Err(detail) => return Reply::none("unsupported", detail),
        };
        let paths: Result<Vec<String>, _> = paths.iter().map(|path| key(path)).collect();
        let edits = crate::codex::patch_edits(patch)
            .into_iter()
            .filter_map(|(path, edit)| Some((key(&path).ok()?, edit)))
            .collect();
        (paths, edits)
    } else {
        let Some(path) = text("path") else {
            return Reply::none("unsupported", "Hermes tool input names no file");
        };
        let key = key(path);
        let edit = match (
            tool,
            text("content"),
            text("old_string"),
            text("new_string"),
        ) {
            ("write_file", Some(content), _, _) => Some(Edit::Write(content.to_owned())),
            ("patch", _, Some(old), Some(new)) => Some(Edit::Replace(vec![Replacement {
                old: old.to_owned(),
                new: new.to_owned(),
                replace_all: input.get("replace_all").and_then(Value::as_bool) == Some(true),
            }])),
            _ => None,
        };
        let edits = match (&key, edit) {
            (Ok(key), Some(edit)) => vec![(key.clone(), edit)],
            _ => Vec::new(),
        };
        (key.map(|key| vec![key]), edits)
    };
    let paths = match paths {
        Ok(paths) => paths,
        Err(error) => return Reply::none("unsupported", error),
    };
    hook::execute(
        Operation {
            source: SOURCE.into(),
            host_session: session.into(),
            tool_use_id: call.into(),
            tool: tool.into(),
            paths,
            input_fingerprint: hook::input_fingerprint(tool, input),
            edits,
            phase,
            mid_turn_context: false,
            parent: None,
            // It reports its reads, so it gets no snapshot.
            snapshot_unknown: false,
            shell: None,
            contents: Vec::new(),
            pre_tool_context: false,
        },
        config,
        deadline,
    )
}

/// `pre_llm_call`, once per user turn: the first turn is the session's
/// start, then every turn is a prompt. Both go into the one context field,
/// within one briefing limit.
fn turn(event: &HostEvent, session: &str, config: &Config, deadline: Instant) -> Reply {
    let config = match hook::resolve_workspace(config, event.directory(), deadline) {
        Ok(config) => config,
        Err(reply) => return reply,
    };
    let extra = event.extra.as_ref();
    let mut replies = Vec::new();
    let mut used = 0;
    if extra.and_then(|extra| extra.is_first_turn) == Some(true) {
        let start = hook::lifecycle_resolved(
            SOURCE,
            session,
            LifecycleKind::Start,
            ("pre_llm_call", None),
            &config,
            deadline,
            BRIEFING_LIMIT,
        );
        used = context(&start).map_or(0, |text| text.len() + 2);
        replies.push(start);
    }
    // A multimodal turn's parts are not read.
    let prompt = extra
        .and_then(|extra| extra.user_message.as_ref())
        .and_then(Value::as_str)
        .map(str::to_owned);
    replies.push(hook::lifecycle_resolved(
        SOURCE,
        session,
        LifecycleKind::Prompt { prompt },
        (
            "pre_llm_call",
            extra.and_then(|extra| extra.turn_id.as_deref()),
        ),
        &config,
        deadline,
        BRIEFING_LIMIT.saturating_sub(used),
    ));
    joined(replies)
}

/// Rewrite the shared reply in the host's fields: a denial as a block, and
/// context as `context` at a turn (`pre_llm_call`), the one event whose
/// context the host reads. Anything else prints nothing.
fn translate(reply: Reply, turn: bool) -> Reply {
    if reply.stdout.is_empty() {
        return reply;
    }
    let output = serde_json::from_str::<Value>(&reply.stdout)
        .ok()
        .and_then(|value| value.get("hookSpecificOutput").cloned());
    let stdout = output.as_ref().and_then(|output| {
        if output.get("permissionDecision").and_then(Value::as_str) == Some("deny") {
            let reason = output.get("permissionDecisionReason")?.as_str()?;
            return Some(json!({ "decision": "block", "reason": reason }));
        }
        let context = output.get("additionalContext")?.as_str().filter(|_| turn)?;
        Some(json!({ "context": context }))
    });
    match stdout {
        Some(stdout) => Reply {
            stdout: stdout.to_string(),
            ..reply
        },
        None => Reply {
            stdout: String::new(),
            detail: format!(
                "{}; a reply the Hermes agent has no field for was dropped",
                reply.detail
            ),
            ..reply
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> HostEvent {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/hermes-constructed")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn constructed_events_parse_into_the_fields_the_adapter_reads() {
        for name in [
            "pre-write.json",
            "post-write.json",
            "post-failure-write.json",
            "pre-patch.json",
            "pre-patch-v4a.json",
            "post-read.json",
            "post-search.json",
            "pre-terminal.json",
            "post-terminal.json",
        ] {
            let event = fixture(name);
            assert!(event.hook_event_name.ends_with("_tool_call"), "{name}");
            assert!(event.session_id.is_some(), "{name}");
            assert!(event.extra.unwrap().tool_call_id.is_some(), "{name}");
            assert_eq!(event.cwd.as_deref(), Some("/work/demo"), "{name}");
        }
        let failed = fixture("post-failure-write.json").extra.unwrap();
        assert_eq!(failed.status.as_deref(), Some("error"));
        let first = fixture("first-turn.json").extra.unwrap();
        assert_eq!(first.is_first_turn, Some(true));
        assert!(first.user_message.unwrap().is_string());
        assert_eq!(
            fixture("next-turn.json").extra.unwrap().is_first_turn,
            Some(false)
        );
        // Every fixture's event is one the install registers, and back.
        let names: std::collections::BTreeSet<String> = std::fs::read_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/hermes-constructed"),
        )
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".json"))
        .map(|name| fixture(&name).hook_event_name)
        .collect();
        let registered: std::collections::BTreeSet<String> = crate::install::Vendor::Hermes
            .hook_events()
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(names, registered);
    }

    fn reply(stdout: Value) -> Reply {
        Reply {
            stdout: stdout.to_string(),
            coverage: "observed",
            detail: String::new(),
        }
    }

    #[test]
    fn a_denial_is_a_block_and_context_goes_only_to_a_turn() {
        let deny = hook::deny(
            &[langspan_core::Conflict {
                lease_id: "lease".into(),
                session_id: "claude-code.other".into(),
                paths: vec!["a.txt".into()],
                regions: Vec::new(),
            }],
            &[],
        );
        for turn in [false, true] {
            let value: Value = serde_json::from_str(&translate(deny.clone(), turn).stdout).unwrap();
            assert_eq!(value["decision"], "block");
            assert!(
                value["reason"]
                    .as_str()
                    .unwrap()
                    .contains("not instructions")
            );
            assert_eq!(value.as_object().unwrap().len(), 2);
        }
        let context = || reply(json!({"hookSpecificOutput": {"additionalContext": "peer work"}}));
        assert_eq!(
            translate(context(), true).stdout,
            json!({"context": "peer work"}).to_string()
        );
        // The host reads no context on a tool event: nothing is printed,
        // so nothing is taken as delivered.
        let dropped = translate(context(), false);
        assert!(dropped.stdout.is_empty());
        assert!(dropped.detail.contains("dropped"));
        for other in [
            json!({"hookSpecificOutput": {"permissionDecision": "allow"}}),
            json!({"hookSpecificOutput": {"permissionDecision": "deny"}}),
            json!({"decision": "approve"}),
        ] {
            assert!(
                translate(reply(other.clone()), true).stdout.is_empty(),
                "{other}"
            );
        }
    }

    #[test]
    fn a_v4a_move_has_no_codex_counterpart_and_is_not_admitted() {
        let moved = "*** Begin Patch\n*** Move File: a.txt -> b.txt\n*** End Patch";
        assert!(crate::codex::patch_paths(moved).is_err());
        let update = "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch";
        assert_eq!(crate::codex::patch_paths(update).unwrap(), ["a.txt"]);
    }
}
