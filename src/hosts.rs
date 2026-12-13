//! The host catalog: the hosts LangSpan supports, their session namespaces,
//! the tools each can stand in for, and the host settings shared by install
//! and the hook adapters.
pub(crate) mod home;
pub(crate) mod port;
pub(crate) mod tool_names;
pub(crate) mod vendor;
pub(crate) mod wake;

use std::time::Duration;

pub(crate) const CLAUDE_CODE_SOURCE: &str = langspan_core::CLAUDE_CODE_HOST;
/// The core names a Codex session by this prefix of its ID (issue #129).
pub(crate) const CODEX_SOURCE: &str = langspan_core::CODEX_HOST;
pub(crate) const CURSOR_SOURCE: &str = langspan_core::CURSOR_HOST;
/// The session namespace: a conversation is `antigravity.<conversationId>`.
pub(crate) const ANTIGRAVITY_SOURCE: &str = langspan_core::ANTIGRAVITY_HOST;
/// A Hermes agent session is `hermes.<session_id>` (ADR 0053).
pub(crate) const HERMES_SOURCE: &str = langspan_core::HERMES_HOST;

/// The host directory overrides a service keeps from setup's environment,
/// the ones `UserHome::files` reads. Directory names only, never a secret.
/// A coordinator started on demand makes the same ones absolute.
pub(crate) const HOST_DIRS: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME"];

/// How long one watcher runs at most. A longer turn falls back to the next
/// hook's briefing for what changes after this.
pub const WATCH_LIMIT: Duration = Duration::from_secs(20 * 60);
/// The hook entry's `timeout`, in seconds: past `WATCH_LIMIT`, so the host
/// never stops a watcher that is about to stop itself.
pub const WATCHER_TIMEOUT_SECONDS: u64 = WATCH_LIMIT.as_secs() + 60;

/// A host's name as people know it.
pub(crate) fn display_name(host: &str) -> String {
    match host {
        "claude-code" => "Claude Code".into(),
        "codex" => "Codex".into(),
        "cursor" => "Cursor".into(),
        "antigravity" => "Antigravity".into(),
        "gemini-cli" => "Gemini CLI".into(),
        "grok" => "Grok Build".into(),
        other => other.into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn display_name_reads_the_host_table_and_keeps_unknown_ids() {
        assert_eq!(super::display_name("gemini-cli"), "gemini-cli");
        assert_eq!(super::display_name("hermes"), "Hermes");
        assert_eq!(super::display_name("grok"), "Grok Build");
        assert_eq!(super::display_name("codex"), "Codex");
        assert_eq!(super::display_name("other"), "other");
    }
}
