use super::vendor::Vendor;
use langspan_core::ToolResult;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

pub(crate) const REASON_LIMIT: usize = 600;
pub(crate) const NEXT_LIMIT: usize = 256;
#[derive(Debug, Clone)]
pub struct Config {
    pub state_dir: PathBuf,
    pub workspace_id: String,
    pub root: PathBuf,
    pub ttl_ms: u64,
    pub budget: Duration,
    pub share_prompt: bool,
    pub vendor: Vendor,
    pub native_grok: bool,
    pub registered: bool,
}

impl Config {
    pub(crate) fn source(&self) -> &'static str {
        match self.native_grok {
            true => super::vendor::GROK_BUILD,
            false => self.vendor.name(),
        }
    }

    pub fn new(state_dir: PathBuf, vendor: Vendor) -> Self {
        Self {
            state_dir,
            workspace_id: String::new(),
            root: PathBuf::new(),
            ttl_ms: 30_000,
            budget: Duration::from_millis(1500),
            share_prompt: true,
            vendor,
            native_grok: false,
            registered: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub stdout: String,
    pub coverage: &'static str,
    pub detail: String,
    pub message_output: Vec<OutputConfirmation>,
    pub(crate) unfinished: Vec<std::sync::Arc<std::fs::File>>,
}

pub(crate) type OutputConfirmation = (langspan_core::Command, std::sync::Arc<std::fs::File>);

impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        self.stdout == other.stdout
            && self.coverage == other.coverage
            && self.detail == other.detail
            && self
                .message_output
                .iter()
                .map(|(command, _)| command)
                .eq(other.message_output.iter().map(|(command, _)| command))
    }
}

impl Eq for Reply {}

impl Reply {
    pub(crate) fn not_read(detail: &str) -> Self {
        Self::none("not_read", detail)
    }
    pub fn none(coverage: &'static str, detail: impl Into<String>) -> Self {
        Self {
            stdout: String::new(),
            coverage,
            detail: detail.into(),
            message_output: Vec::new(),
            unfinished: Vec::new(),
        }
    }

    pub(crate) fn deny(
        coverage: &'static str,
        (next, why): (&str, &str),
        detail: impl Into<String>,
    ) -> Self {
        debug_assert!(next.chars().count() <= NEXT_LIMIT, "too long: {next}");
        let stdout = json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": format!("{next} {why}").trim_end(),
            }
        });
        Self {
            stdout: stdout.to_string(),
            ..Self::none(coverage, detail)
        }
    }

    pub(crate) fn told(event: &str, context: &str) -> String {
        json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": context}})
            .to_string()
    }

    pub(crate) fn timed(self, started: std::time::Instant) -> Self {
        let detail = format!("{} ({} ms)", self.detail, started.elapsed().as_millis());
        Self { detail, ..self }
    }
}

pub(crate) fn context(reply: &Reply) -> Option<String> {
    serde_json::from_str::<Value>(&reply.stdout)
        .ok()?
        .get("hookSpecificOutput")?
        .get("additionalContext")?
        .as_str()
        .map(str::to_owned)
}

pub(crate) fn joined(replies: Vec<Reply>) -> Reply {
    if replies.len() == 1 {
        return replies
            .into_iter()
            .next()
            .unwrap_or_else(|| Reply::none("unknown", ""));
    }
    let contexts: Vec<String> = replies.iter().filter_map(context).collect();
    let failed = |reply: &&Reply| {
        matches!(
            reply.coverage,
            "no_repository" | "git_failed" | "git_slow" | "unsupported" | "unknown" | "timeout"
        )
    };
    let coverage = replies
        .iter()
        .find(|reply| context(reply).is_some())
        .or_else(|| replies.iter().find(|reply| !failed(reply)))
        .or(replies.first())
        .map_or("unknown", |reply| reply.coverage);
    let detail = replies
        .iter()
        .map(|reply| reply.detail.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let stdout = if contexts.is_empty() {
        String::new()
    } else {
        json!({ "hookSpecificOutput": {
            "additionalContext": contexts.join("\n\n")
        }})
        .to_string()
    };
    Reply {
        unfinished: replies
            .iter()
            .filter(|r| context(r).is_some())
            .flat_map(|r| r.unfinished.iter().cloned())
            .collect(),
        message_output: replies
            .into_iter()
            .filter(|reply| context(reply).is_some())
            .flat_map(|reply| reply.message_output)
            .collect(),
        stdout,
        coverage,
        detail,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identities {
    pub session_id: String,
    pub operation_id: String,
    pub admit: String,
    pub complete: String,
}

#[derive(Debug, Clone, Copy)]
pub enum Phase {
    Pre,
    Post(ToolResult),
    Read,
    ShellPre {
        unknown: Option<&'static str>,
        background: bool,
    },
    ShellPost {
        background: bool,
        ran: bool,
    },
}

#[derive(Debug, Clone)]
pub struct ShellCall {
    pub command: String,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleKind {
    Start,
    /// The prompt as the host submitted it. What of it is recorded (its
    /// summary) or looked up in the source index (its names, never
    /// recorded) is decided in `lifecycle` from the settings of the
    /// workspace the event resolves to, so a linked worktree's own opt-outs
    /// hold (`resolve_workspace`). It never leaves this process otherwise.
    Prompt {
        prompt: Option<String>,
    },
    End,
}
