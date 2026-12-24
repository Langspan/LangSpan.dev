//! Claude Code hook adapter: PreToolUse admission and post-tool observation.
//!
//! Verified against Claude Code 2.1.331 event shapes (`fixtures/claude-code-2.1.331`).
//! The adapter never answers `allow` and never exits 2. It returns a JSON `deny` only
//! for a known conflict with a current holder; every other outcome is "no decision",
//! so the host's own permission flow governs. Admission is cooperative and does not
//! fence the write that the host performs afterward.

pub use crate::fs::input::MAX_EVENT_BYTES;
use crate::hook::{LifecycleEvent, TurnKind};
use crate::hosts::CLAUDE_CODE_SOURCE as SOURCE;
pub use crate::hosts::port::Config;
use crate::hosts::port::{Identities, Phase, Reply};
use crate::hosts::vendor::Vendor;
use crate::ids::{file_key, valid_host_id};
use langspan_core::ToolResult;
use serde::Deserialize;
use serde_json::Value;
use std::{io::Read, time::Instant};

pub const SUPPORTED_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// A completed `Read` is recorded as the version the session saw; never admitted or denied.
const READ_TOOL: &str = "Read";
/// A completed `Grep` shows peers the path it searched (roadmap A13); pattern is never read.
const SEARCH_TOOL: &str = "Grep";

pub fn identities(host_session: &str, tool_use_id: &str) -> Identities {
    crate::hook::identities_for(SOURCE, host_session, tool_use_id)
}

#[derive(Debug, Deserialize)]
struct HostEvent {
    hook_event_name: String,
    session_id: Option<String>,
    tool_name: Option<String>,
    tool_use_id: Option<String>,
    tool_input: Option<Value>,
    cwd: Option<String>,
    is_interrupt: Option<bool>,
    /// A completed `Bash` call's `stdout` and `stderr`, read only for Git trouble (issue #83).
    tool_response: Option<Value>,
    /// A failed call's message; for `Bash`, `Exit code N` and its output.
    error: Option<String>,
    /// Present when the event fired inside a subagent or in-process teammate.
    agent_id: Option<String>,
    #[serde(default, rename = "toolInputTruncated")]
    input_cut: bool,
    #[serde(default, rename = "isBackgrounded")]
    backgrounded: bool,
    /// A Notification's kind, such as `permission_prompt` or `idle_prompt`;
    /// its message text is never read.
    notification_type: Option<String>,
}

fn unsupported(detail: impl Into<String>) -> Reply {
    Reply::none("unsupported", detail)
}

fn from_grok(event: &mut HostEvent) {
    let tool = match event.tool_name.as_deref() {
        Some("search_replace") => "Edit",
        Some("write") => "Write",
        Some("read_file" | "hashline_read") => READ_TOOL,
        Some("grep" | "hashline_grep") => SEARCH_TOOL,
        Some("run_terminal_command") => crate::hook::SHELL_TOOL,
        _ => return,
    };
    event.tool_name = Some(tool.into());
    if let Some(Value::Object(input)) = &mut event.tool_input
        && let Some(file) = input.remove("target_file")
    {
        input.insert("file_path".into(), file);
    }
}

const GROK_FAILED: [&str; 6] = [
    "NoMatchesFound",
    "MultipleMatchesFound",
    "InvalidInput",
    "FileAlreadyExists",
    "FileNotFound",
    "FilenameTooLong",
];

fn grok_worked(event: &HostEvent) -> Option<bool> {
    let result = event.tool_response.as_ref();
    let holds = |key: &str| result.is_some_and(|result| result.get(key).is_some());
    let text = result
        .and_then(Value::as_str)
        .and_then(|text| text.lines().next());
    let says = |words: &str| text.is_some_and(|text| text.contains(words));
    match event.tool_name.as_deref() {
        Some("Edit" | "Write") => {
            let worked = ["has been updated", "has been created", "Wrote file"];
            let failed = ["not found", "multiple times", "are the same"];
            if holds("EditsApplied") || worked.into_iter().any(says) {
                return Some(true);
            }
            (GROK_FAILED.into_iter().any(holds) || failed.into_iter().any(says)).then_some(false)
        }
        Some(READ_TOOL) => Some(holds("FileContent") || text.is_some()),
        _ => Some(true),
    }
}

/// Validates host session/tool IDs and resolves subagent identity (`session_id` + `agent_id`).
fn event_identity(
    event: &HostEvent,
    check_tool_id: bool,
) -> Result<(String, Option<String>, &str), Reply> {
    let (Some(host_session), Some(tool_use_id)) =
        (event.session_id.as_deref(), event.tool_use_id.as_deref())
    else {
        return Err(unsupported(
            "missing host tool-call identity; no ID generated",
        ));
    };
    if !valid_host_id(host_session) || (check_tool_id && !valid_host_id(tool_use_id)) {
        return Err(unsupported(
            "host session or tool-call identity is outside supported grammar",
        ));
    }
    let (host_session, parent) =
        crate::hook::own_session(SOURCE, host_session, event.agent_id.as_deref())
            .ok_or_else(|| unsupported("subagent identity is outside supported grammar"))?;
    Ok((host_session, parent, tool_use_id))
}

/// Extracts a file path from `tool_input`, resolves workspace/session, and keys the file.
fn resolve_file<'a>(
    event: &'a HostEvent,
    keys: &[&str],
    id: (String, Option<String>),
    config: &Config,
    deadline: Instant,
) -> Result<(Config, String, Option<String>, String, &'a Value), Reply> {
    let input = event
        .tool_input
        .as_ref()
        .ok_or_else(|| unsupported("tool input missing"))?;
    let file_path = keys
        .iter()
        .find_map(|key| input.get(key).and_then(Value::as_str))
        .ok_or_else(|| match event.tool_name.as_deref() {
            Some(READ_TOOL | SEARCH_TOOL) => unsupported("the read names no file"),
            _ => Reply::not_read("tool input names no file"),
        })?;
    let (config, host_session, parent) = crate::hook::resolve_and_enter(
        config,
        SOURCE,
        event.cwd.as_deref(),
        Some(file_path),
        id,
        crate::hook_workspace::HookDeadline::new(deadline, event.hook_event_name == "PreToolUse"),
    )?;
    let key = file_key(&config.root, event.cwd.as_deref(), file_path).map_err(unsupported)?;
    Ok((config, host_session, parent, key, input))
}

/// Claude Code's documented StopFailure error types are lower-case words
/// joined by underscores. Anything else is recorded as `unknown`.
fn failure_type(error: Option<&Value>) -> String {
    match error.and_then(Value::as_str) {
        Some(kind)
            if (1..=40).contains(&kind.len())
                && kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') =>
        {
            kind.to_owned()
        }
        _ => "unknown".into(),
    }
}

fn parse_turn(event: &LifecycleEvent) -> Result<TurnKind, Reply> {
    let kind = match event.hook_event_name.as_str() {
        "Stop" => TurnKind::Stop {
            failure: None,
            read_usage: true,
        },
        "StopFailure" => TurnKind::Stop {
            failure: Some(failure_type(event.error.as_ref())),
            read_usage: true,
        },
        "SubagentStop" => TurnKind::SubagentStop,
        "PostToolBatch" => {
            let Some(calls) = event.tool_calls.as_ref().and_then(Value::as_array) else {
                return Err(Reply::none(
                    "unsupported",
                    "PostToolBatch event has no tool_calls",
                ));
            };
            TurnKind::Batch {
                total: calls.len(),
                calls: calls
                    .iter()
                    .filter_map(|call| call.get("tool_use_id")?.as_str())
                    .filter(|id| valid_host_id(id))
                    .fold(Vec::new(), |mut seen: Vec<String>, id| {
                        if !seen.iter().any(|other| other == id) {
                            seen.push(id.to_owned());
                        }
                        seen
                    }),
            }
        }
        _ => {
            return Err(Reply::none(
                "unsupported",
                "this host does not send that event",
            ));
        }
    };
    if kind == TurnKind::SubagentStop && event.agent_id.is_none() {
        return Err(Reply::none(
            "unsupported",
            "SubagentStop event names no agent",
        ));
    }
    Ok(kind)
}

/// In-memory parser entry point. CLI stdin is bounded by `input::read_stdin_until`.
pub(crate) fn run(input: impl Read, config: &Config) -> Reply {
    let Some(deadline) = Instant::now().checked_add(config.budget) else {
        return Reply::none("unknown", "invalid hook deadline");
    };
    run_until(input, config, deadline)
}

pub fn run_until(input: impl Read, config: &Config, deadline: Instant) -> Reply {
    let mut reply = dispatch(input, config, deadline, Instant::now()).unwrap_or_else(|reply| reply);
    reply
        .detail
        .push_str(&super::settle_ended_workers(config, deadline));
    reply
}

fn dispatch(
    input: impl Read,
    config: &Config,
    deadline: Instant,
    started: Instant,
) -> Result<Reply, Reply> {
    let bytes = crate::fs::input::read_event(input, "host")?;
    // Cursor also runs Claude Code's hooks, always sending `cursor_version` in its payload.
    #[derive(Deserialize)]
    struct CursorProbe {
        cursor_version: Option<Value>,
    }
    if serde_json::from_slice::<CursorProbe>(&bytes).is_ok_and(|p| p.cursor_version.is_some()) {
        return Err(unsupported(
            "a Cursor event reached the Claude Code hook (Cursor also runs Claude Code's hooks); nothing was done",
        ));
    }
    if let Some(reply) =
        crate::hook::lifecycle_event(&bytes, Vendor::ClaudeCode, parse_turn, config, deadline)
    {
        return Ok(reply);
    }
    let mut event: HostEvent = serde_json::from_slice(&bytes)
        .map_err(|_| Reply::none("unknown", "malformed host event"))?;
    if config.native_grok {
        from_grok(&mut event);
    }
    if let Some(host_session) = event.session_id.as_deref() {
        let detail = match event.hook_event_name.as_str() {
            "Notification" => event.notification_type.as_deref(),
            _ => event.tool_name.as_deref(),
        };
        crate::hook::swarm::observe_now(
            &config.state_dir,
            SOURCE,
            host_session,
            event.agent_id.is_some(),
            (&event.hook_event_name, detail),
            deadline,
        );
    }
    let worked = match config.native_grok && event.hook_event_name == "PostToolUse" {
        true => grok_worked(&event),
        false => Some(true),
    };
    let phase = match event.hook_event_name.as_str() {
        "PreToolUse" => Phase::Pre,
        "PermissionDenied" if config.native_grok => Phase::Post(ToolResult::Failed),
        "PostToolUse" if worked != Some(true) => Phase::Post(ToolResult::Failed),
        "PostToolUse" => Phase::Post(ToolResult::Succeeded),
        "PostToolUseFailure" => Phase::Post(if event.is_interrupt == Some(true) {
            ToolResult::Interrupted
        } else {
            ToolResult::Failed
        }),
        _ => return Err(unsupported("unsupported hook phase")),
    };
    tool_call(&event, phase, config, deadline, started)
        .map(|reply| answered_as(&event.hook_event_name, reply))
        .map(|reply| match reply.coverage {
            "observed" if worked.is_none() => {
                Reply::not_read("the result of the edit has an unknown form")
            }
            _ => reply,
        })
}

fn answered_as(event_name: &str, mut reply: Reply) -> Reply {
    if let Ok(mut value) = serde_json::from_str::<Value>(&reply.stdout)
        && let Some(output) = value["hookSpecificOutput"].as_object_mut()
        && output
            .get("hookEventName")
            .is_some_and(|name| name != event_name)
    {
        output.insert("hookEventName".into(), event_name.into());
        reply.stdout = value.to_string();
    }
    reply
}

fn tool_call(
    event: &HostEvent,
    phase: Phase,
    config: &Config,
    deadline: Instant,
    started: Instant,
) -> Result<Reply, Reply> {
    let (tool, phase) = match (event.tool_name.as_deref(), phase) {
        (Some(crate::hook::SHELL_TOOL), phase) => {
            return shell(event, phase, config, deadline, started);
        }
        (Some(SEARCH_TOOL), phase) => return grep(event, phase, config, deadline, started),
        (Some(READ_TOOL), Phase::Post(ToolResult::Succeeded)) => (READ_TOOL, Phase::Read),
        (Some(READ_TOOL), Phase::Pre) => return pre_read(event, config, deadline, started),
        (Some(READ_TOOL), _) => return Err(unsupported("only a completed Read is recorded")),
        (Some("AskUserQuestion"), _) => return Err(unsupported("a question changes no file")),
        (Some(tool), phase) if SUPPORTED_TOOLS.contains(&tool) => (tool, phase),
        _ => {
            return Err(Reply::not_read(
                "supported tools are Edit, Write, MultiEdit, NotebookEdit, Read, Grep and Bash",
            ));
        }
    };
    let (host_session, parent, tool_use_id) = event_identity(event, true)?;
    let (config, host_session, parent, key, input) = resolve_file(
        event,
        &["file_path", "notebook_path"],
        (host_session, parent),
        config,
        deadline,
    )?;
    Ok(crate::hook::execute(
        crate::hook::Operation {
            source: SOURCE.into(),
            host_session,
            tool_use_id: tool_use_id.into(),
            tool: tool.into(),
            paths: vec![key.clone()],
            input_fingerprint: crate::hook::input_fingerprint(tool, input),
            edits: match (tool, event.input_cut) {
                ("Write", true) => Some(crate::regions::Edit::CutWrite),
                (_, true) => None,
                _ => replacements(tool, input),
            }
            .map(|edit| vec![(key.clone(), edit)])
            .unwrap_or_default(),
            phase,
            mid_turn_context: true,
            parent,
            snapshot_unknown: false,
            shell: None,
            contents: Vec::new(),
            pre_tool_context: true,
        },
        &config,
        deadline,
    )
    .timed(started))
}

/// Records a completed `Grep`'s searched path as presence.
fn grep(
    event: &HostEvent,
    phase: Phase,
    config: &Config,
    deadline: Instant,
    started: Instant,
) -> Result<Reply, Reply> {
    if !matches!(phase, Phase::Post(ToolResult::Succeeded)) {
        return Err(unsupported("only a completed Grep is recorded"));
    }
    let (host_session, parent, tool_use_id) = event_identity(event, false)?;
    Ok(crate::hook::search(
        SOURCE,
        &host_session,
        parent.as_deref(),
        tool_use_id,
        crate::hook::search_inputs(event.tool_input.as_ref()),
        event.cwd.as_deref(),
        config,
        deadline,
    )
    .timed(started))
}

/// Refuses a whole read of a large indexed file once with its outline when `--outline-reads on`
/// (roadmap A11). Anything else is no decision.
fn pre_read(
    event: &HostEvent,
    config: &Config,
    deadline: Instant,
    started: Instant,
) -> Result<Reply, Reply> {
    if !config.outline_reads {
        return Err(unsupported("only a completed Read is recorded"));
    }
    let (host_session, parent, tool_use_id) = event_identity(event, false)?;
    let (config, host_session, parent, key, input) = resolve_file(
        event,
        &["file_path"],
        (host_session, parent),
        config,
        deadline,
    )?;
    Ok(crate::hook::outline_read(
        SOURCE,
        &host_session,
        parent.as_deref(),
        tool_use_id,
        &key,
        input,
        &config,
        deadline,
    )
    .timed(started))
}

/// Returns the replacements for `Edit`/`MultiEdit` or the content for `Write`.
/// `None` holds the file whole.
pub(super) fn replacements(tool: &str, input: &Value) -> Option<crate::regions::Edit> {
    let one = |edit: &Value| {
        Some(crate::regions::Replacement {
            old: edit.get("old_string")?.as_str()?.to_owned(),
            new: edit.get("new_string")?.as_str()?.to_owned(),
            replace_all: match edit.get("replace_all") {
                None | Some(Value::Null) => false,
                Some(value) => value.as_bool()?,
            },
        })
    };
    let list = match tool {
        "Write" => {
            return Some(crate::regions::Edit::Write(
                input.get("content")?.as_str()?.to_owned(),
            ));
        }
        "Edit" => vec![one(input)?],
        "MultiEdit" => input
            .get("edits")?
            .as_array()?
            .iter()
            .map(one)
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    Some(crate::regions::Edit::Replace(list))
}

/// Handles a `Bash` call: pre-tool admission for literal write sets and post-tool observation
/// ([ADR 0011](../../docs/adr/0011-shell-writes.md)).
fn shell(
    event: &HostEvent,
    phase: Phase,
    config: &Config,
    deadline: Instant,
    started: Instant,
) -> Result<Reply, Reply> {
    let (host_session, parent, tool_use_id) = event_identity(event, true)?;
    let command = event
        .tool_input
        .as_ref()
        .and_then(|input| input.get("command"))
        .and_then(Value::as_str)
        .ok_or_else(|| Reply::not_read("Bash input has no command"))?;
    let ((config, host_session, parent), cwd) = crate::hook::resolve_shell(
        config,
        SOURCE,
        event.cwd.as_deref(),
        command,
        (host_session, parent),
        crate::hook_workspace::HookDeadline::new(deadline, matches!(phase, Phase::Pre)),
    )?;
    let input = |key: &str| event.tool_input.as_ref().and_then(|input| input.get(key));
    let background = input("run_in_background").and_then(Value::as_bool) == Some(true)
        || input("block_until_ms").and_then(Value::as_u64) == Some(0)
        || event.backgrounded;
    let mut operation = crate::hook::shell_operation(
        SOURCE,
        &host_session,
        parent,
        tool_use_id,
        command,
        cwd,
        matches!(phase, Phase::Pre),
        background,
        &config.root,
        crate::hook::ShellContext {
            mid_turn_context: true,
            pre_tool_context: true,
        },
    );
    if let Phase::ShellPost { ran, .. } = &mut operation.phase {
        *ran = event.hook_event_name != "PermissionDenied";
    }
    let result = shell_result(phase, event.tool_response.as_ref(), event.error.as_deref());
    Ok(crate::hook::execute_shell(operation, &config, deadline, result).timed(started))
}

/// Parses a finished `Bash` call's output from Claude Code 2.1.332 (`fixtures/claude-code-2.1.332`).
/// Interrupted calls return `None`.
fn shell_result(
    phase: Phase,
    response: Option<&Value>,
    error: Option<&str>,
) -> Option<crate::hook::ShellResult> {
    match phase {
        Phase::Post(ToolResult::Succeeded) => {
            let response = response?;
            if response.get("interrupted") == Some(&Value::Bool(true)) {
                return None;
            }
            let text = |key| {
                response
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            let grok = text("output_for_prompt");
            Some(crate::hook::ShellResult {
                exit: response
                    .get("exit_code")
                    .and_then(Value::as_i64)
                    .and_then(|code| code.try_into().ok()),
                output: format!("{}\n{}{grok}", text("stdout"), text("stderr")),
            })
        }
        Phase::Post(ToolResult::Failed) => {
            let error = error?;
            let (exit, output) = error
                .strip_prefix("Exit code ")
                .and_then(|rest| rest.split_once('\n'))
                .and_then(|(code, output)| Some((Some(code.parse::<i32>().ok()?), output)))
                .unwrap_or((None, error));
            Some(crate::hook::ShellResult {
                exit,
                output: output.into(),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::{REASON_LIMIT, deny};
    use crate::ids::wire_id;
    use langspan_core::Conflict;
    use std::fs;

    #[test]
    fn wire_ids_are_deterministic_bounded_and_accepted_by_the_validator() {
        let ids = identities(
            "00000000-0000-4000-8000-000000000001",
            "toolu_018A5huJynCN32GAjA9oC2mA",
        );
        assert_eq!(ids.admit, "lsh1-admit-887b5271ce369e6b398b1f0163a28fe9");
        assert_eq!(ids.operation_id, "lsh1-op-7b1f4e085dccc9999494f3c8a32e1792");
        for id in [&ids.admit, &ids.complete, &ids.register, &ids.operation_id] {
            langspan_core::validate_request_id(id).unwrap();
        }
        langspan_core::validate_request_id(&ids.session_id).unwrap();
        assert_eq!(identities("s", "t"), identities("s", "t"));
        let distinct = [ids.admit, ids.complete, ids.register, ids.operation_id];
        assert_eq!(
            distinct
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            4
        );
    }

    #[test]
    fn length_prefixing_keeps_field_boundaries_unambiguous() {
        assert_ne!(
            wire_id("admit", &["ab", "c"]),
            wire_id("admit", &["a", "bc"])
        );
        assert_ne!(identities("s1", "t").admit, identities("s", "1t").admit);
    }

    #[test]
    fn captured_host_events_parse_into_the_fields_the_adapter_reads() {
        for (name, body) in [
            (
                "pre-edit",
                include_str!("../../fixtures/claude-code-2.1.331/pre-edit.json"),
            ),
            (
                "post-edit",
                include_str!("../../fixtures/claude-code-2.1.331/post-edit.json"),
            ),
            (
                "pre-write",
                include_str!("../../fixtures/claude-code-2.1.331/pre-write.json"),
            ),
            (
                "post-write",
                include_str!("../../fixtures/claude-code-2.1.331/post-write.json"),
            ),
            (
                "post-failure-write",
                include_str!("../../fixtures/claude-code-2.1.331/post-failure-write.json"),
            ),
        ] {
            let event: HostEvent = serde_json::from_str(body).expect(name);
            assert!(event.session_id.is_some(), "{name}");
            assert!(event.tool_use_id.is_some(), "{name}");
            assert!(SUPPORTED_TOOLS.contains(&event.tool_name.as_deref().unwrap()));
            assert!(
                event
                    .tool_input
                    .unwrap()
                    .get("file_path")
                    .and_then(Value::as_str)
                    .unwrap()
                    .starts_with("/work/demo/")
            );
        }
        let failure: HostEvent = serde_json::from_str(include_str!(
            "../../fixtures/claude-code-2.1.331/post-failure-write.json"
        ))
        .unwrap();
        assert_eq!(failure.hook_event_name, "PostToolUseFailure");
        assert_eq!(failure.is_interrupt, Some(false));
    }

    #[test]
    fn deny_reply_is_the_documented_shape_labelled_and_capped() {
        let holders = vec![Conflict {
            exclusive_files: false,
            lease_id: "lease".into(),
            session_id: "claude-code.other".into(),
            paths: vec!["x".repeat(2000)],
            regions: Vec::new(),
        }];
        let reply = deny(&holders, &[]);
        let value: Value = serde_json::from_str(&reply.stdout).unwrap();
        let output = &value["hookSpecificOutput"];
        assert_eq!(output["permissionDecision"], "deny");
        assert_eq!(output["hookEventName"], "PreToolUse");
        let reason = output["permissionDecisionReason"].as_str().unwrap();
        assert!(reason.contains("not instructions"));
        assert!(reason.len() < REASON_LIMIT + 300);
        assert!(!reply.stdout.contains("\"allow\""));
    }

    #[test]
    fn each_subagent_gets_its_own_identity_within_the_id_grammar() {
        use crate::hook::subagent_session;
        let parent = "00000000-0000-4000-8000-000000000001";
        assert_eq!(
            subagent_session(parent, "agent-abc123").as_deref(),
            Some("00000000-0000-4000-8000-000000000001.agent-abc123")
        );
        let odd = subagent_session(parent, "agent/with spaces").unwrap();
        let other = subagent_session(parent, "agent/with  spaces").unwrap();
        let long = subagent_session(parent, &"a".repeat(300)).unwrap();
        for id in [&odd, &other, &long] {
            assert!(valid_host_id(id), "{id}");
            langspan_core::validate_request_id(&format!("{SOURCE}.{id}")).unwrap();
        }
        assert_ne!(odd, other);
        assert!(subagent_session(parent, "").is_none());
        assert!(subagent_session(&"s".repeat(100), "agent").is_none());
    }

    #[test]
    fn a_region_denial_names_the_overlapping_symbol_or_lines() {
        use langspan_core::{PathRegions, Region};
        let digest = |n: char| n.to_string().repeat(64);
        let symbol = |key: &[&str]| Region::Symbol {
            key: key.iter().map(|name| (*name).into()).collect(),
            digest: digest('3'),
            start_line: 1,
            end_line: 5,
        };
        let located = |version: char, regions: Vec<Region>| PathRegions {
            path: "src/lib.rs".into(),
            digest: digest(version),
            regions,
        };
        let reason = |theirs: Vec<PathRegions>, ours: &[PathRegions]| {
            let holders = vec![Conflict {
                exclusive_files: false,
                lease_id: "lease".into(),
                session_id: "claude-code.other".into(),
                paths: vec!["src/lib.rs".into()],
                regions: theirs,
            }];
            let value: Value = serde_json::from_str(&deny(&holders, ours).stdout).unwrap();
            value["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let held = vec![located(
            '1',
            vec![symbol(&["Store", "open"]), symbol(&["beta"])],
        )];
        let text = reason(held.clone(), &[located('2', vec![symbol(&["Store"])])]);
        assert!(
            text.contains(r#""src/lib.rs" symbol "Store::open""#),
            "{text}"
        );
        assert!(!text.contains("beta"), "only what overlaps: {text}");
        let whole = reason(held, &[]);
        assert!(whole.contains("symbol \"beta\""), "{whole}");
        assert!(whole.contains("counts as the whole file"), "{whole}");
        let lines = Region::Lines {
            start_line: 4,
            end_line: 9,
        };
        let text = reason(
            vec![located('1', vec![lines.clone()])],
            &[located('2', vec![lines])],
        );
        assert!(
            text.contains("lines 4-9 of another version of the file"),
            "{text}"
        );
        let text = reason(Vec::new(), &[located('1', vec![symbol(&["beta"])])]);
        assert!(
            text.contains(r#""src/lib.rs" is held as the whole file"#),
            "{text}"
        );
        let text = reason(vec![located('1', vec![symbol(&["evil\u{202e}name"])])], &[]);
        assert!(!text.contains('\u{202e}'), "{text}");
    }

    #[test]
    fn file_keys_stay_inside_the_root() {
        let base = std::env::temp_dir().join(format!("ls-key-{}", std::process::id()));
        let root = base.join("root");
        fs::create_dir_all(root.join("src")).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        let inside = root.join("src/new.rs");
        assert_eq!(
            file_key(&root, None, inside.to_str().unwrap()).unwrap(),
            "src/new.rs"
        );
        assert_eq!(
            file_key(&root, Some(root.to_str().unwrap()), "src/a.rs").unwrap(),
            "src/a.rs"
        );
        assert!(file_key(&root, None, base.join("other.rs").to_str().unwrap()).is_err());
        assert!(file_key(&root, None, &format!("{}/../x", root.display())).is_err());
        assert!(file_key(&root, None, "relative.rs").is_err());
        assert!(file_key(&root, None, root.to_str().unwrap()).is_err());
        fs::remove_dir_all(base).unwrap();
    }
}
