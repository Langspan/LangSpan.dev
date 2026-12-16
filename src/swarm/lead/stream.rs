use super::harness::Harness;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LeadEvent {
    Text(String),
    ToolCall {
        id: String,
        name: String,
        input: String,
    },
    ToolResult {
        id: String,
        output: String,
        failed: bool,
    },
    Done {
        session: Option<String>,
    },
    Error(String),
}

const SHOWN_LINE: usize = 200;

pub(crate) struct Parser {
    harness: Harness,
    session: Option<String>,
    started: BTreeSet<String>,
    finished: bool,
}

impl Parser {
    pub(crate) fn new(harness: Harness) -> Self {
        Self {
            harness,
            session: None,
            started: BTreeSet::new(),
            finished: false,
        }
    }

    pub(crate) fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub(crate) fn finished(&self) -> bool {
        self.finished
    }

    pub(crate) fn line(&mut self, line: &str) -> Vec<LeadEvent> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            let shown: String = line.chars().take(SHOWN_LINE).collect();
            return vec![LeadEvent::Error(format!(
                "{} wrote a line LangSpan can't read: {shown}",
                self.harness.display_name()
            ))];
        };
        let mut events = Vec::new();
        match self.harness {
            Harness::ClaudeCode => self.claude(&value, &mut events),
            Harness::Codex => self.codex(&value, &mut events),
        }
        events
    }

    fn done(&mut self, events: &mut Vec<LeadEvent>) {
        self.finished = true;
        events.push(LeadEvent::Done {
            session: self.session.clone(),
        });
    }

    fn claude(&mut self, value: &Value, events: &mut Vec<LeadEvent>) {
        if let Some(id) = str_at(value, "/session_id") {
            self.session = Some(id.to_owned());
        }
        match str_at(value, "/type") {
            Some("assistant") => {
                for block in array_at(value, "/message/content") {
                    match str_at(block, "/type") {
                        Some("text") => {
                            if let Some(text) = str_at(block, "/text") {
                                events.push(LeadEvent::Text(text.to_owned()));
                            }
                        }
                        Some("tool_use") => events.push(LeadEvent::ToolCall {
                            id: string_at(block, "/id"),
                            name: string_at(block, "/name"),
                            input: block.get("input").map(Value::to_string).unwrap_or_default(),
                        }),
                        _ => {}
                    }
                }
            }
            Some("user") => {
                for block in array_at(value, "/message/content") {
                    if str_at(block, "/type") == Some("tool_result") {
                        events.push(LeadEvent::ToolResult {
                            id: string_at(block, "/tool_use_id"),
                            output: content_text(block.get("content")),
                            failed: block.get("is_error").and_then(Value::as_bool) == Some(true),
                        });
                    }
                }
            }
            Some("result") => {
                let failed = value.get("is_error").and_then(Value::as_bool) == Some(true)
                    || str_at(value, "/subtype").is_some_and(|s| s != "success");
                if failed {
                    let message = str_at(value, "/result")
                        .filter(|text| !text.is_empty())
                        .or_else(|| str_at(value, "/subtype"))
                        .unwrap_or("the turn failed");
                    events.push(LeadEvent::Error(message.to_owned()));
                }
                self.done(events);
            }
            _ => {}
        }
    }

    fn codex(&mut self, value: &Value, events: &mut Vec<LeadEvent>) {
        match str_at(value, "/type") {
            Some("thread.started") => {
                self.session = str_at(value, "/thread_id").map(str::to_owned);
            }
            Some("item.started") => {
                if let Some(item) = value.get("item")
                    && let Some(call) = codex_call(item)
                {
                    self.started.insert(string_at(item, "/id"));
                    events.push(call);
                }
            }
            Some("item.completed") => {
                if let Some(item) = value.get("item") {
                    self.codex_item(item, events);
                }
            }
            Some("turn.completed") => self.done(events),
            Some("turn.failed") => {
                let message = str_at(value, "/error/message").unwrap_or("the turn failed");
                events.push(LeadEvent::Error(message.to_owned()));
                self.done(events);
            }
            Some("error") => {
                let message = str_at(value, "/message").unwrap_or("Codex reported an error");
                events.push(LeadEvent::Error(message.to_owned()));
            }
            _ => {}
        }
    }

    fn codex_item(&mut self, item: &Value, events: &mut Vec<LeadEvent>) {
        let id = string_at(item, "/id");
        let failed = str_at(item, "/status") == Some("failed");
        let (output, failed) = match str_at(item, "/type") {
            Some("agent_message") => {
                if let Some(text) = str_at(item, "/text") {
                    events.push(LeadEvent::Text(text.to_owned()));
                }
                return;
            }
            Some("error") => {
                let message = str_at(item, "/message").unwrap_or("Codex reported an error");
                events.push(LeadEvent::Error(message.to_owned()));
                return;
            }
            Some("command_execution") => {
                let exit = item.get("exit_code").and_then(Value::as_i64);
                (
                    string_at(item, "/aggregated_output"),
                    failed || exit.is_some_and(|code| code != 0),
                )
            }
            Some("mcp_tool_call") => match item.get("error").filter(|e| !e.is_null()) {
                Some(error) => (shown(error), true),
                None => (item.get("result").map(shown).unwrap_or_default(), failed),
            },
            Some("file_change" | "web_search") => (String::new(), failed),
            _ => return,
        };
        self.codex_result(item, id, output, failed, events);
    }

    fn codex_result(
        &mut self,
        item: &Value,
        id: String,
        output: String,
        failed: bool,
        events: &mut Vec<LeadEvent>,
    ) {
        if !self.started.remove(&id)
            && let Some(call) = codex_call(item)
        {
            events.push(call);
        }
        events.push(LeadEvent::ToolResult { id, output, failed });
    }
}

fn codex_call(item: &Value) -> Option<LeadEvent> {
    let (name, input) = match str_at(item, "/type")? {
        "command_execution" => ("shell".to_owned(), string_at(item, "/command")),
        "mcp_tool_call" => (
            format!(
                "{}.{}",
                string_at(item, "/server"),
                string_at(item, "/tool")
            ),
            item.get("arguments").map(shown).unwrap_or_default(),
        ),
        "file_change" => (
            "edit".to_owned(),
            array_at(item, "/changes")
                .iter()
                .map(|change| {
                    format!(
                        "{} {}",
                        string_at(change, "/kind"),
                        string_at(change, "/path")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "web_search" => ("web_search".to_owned(), string_at(item, "/query")),
        _ => return None,
    };
    Some(LeadEvent::ToolCall {
        id: string_at(item, "/id"),
        name,
        input,
    })
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| str_at(block, "/text"))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn string_at(value: &Value, pointer: &str) -> String {
    str_at(value, pointer).unwrap_or_default().to_owned()
}

fn array_at<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}
