//! The host catalog: the hosts LangSpan supports, their session namespaces,
//! the tools each can stand in for, and the host settings shared by install
//! and the hook adapters.
pub(crate) mod port;
pub(crate) mod tool_names;
pub(crate) mod vendor;

pub(crate) const SKILL_SOURCE: &str = include_str!("skill.md");

pub(crate) const CLAUDE_CODE_SOURCE: &str = langspan_core::CLAUDE_CODE_HOST;
/// The core names a Codex session by this prefix of its ID (issue #129).
pub(crate) const CODEX_SOURCE: &str = langspan_core::CODEX_HOST;
/// The session namespace: a conversation is `antigravity.<conversationId>`.
pub(crate) const ANTIGRAVITY_SOURCE: &str = langspan_core::ANTIGRAVITY_HOST;

/// The host directory overrides a service keeps from setup's environment,
/// the ones `UserHome::files` reads. Directory names only, never a secret.
/// A coordinator started on demand makes the same ones absolute.
pub(crate) const HOST_DIRS: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME"];

/// A host's name as people know it.
pub(crate) fn display_name(host: &str) -> String {
    vendor::display_name(host).map_or_else(|| host.into(), Into::into)
}

#[cfg(test)]
mod tests {
    #[test]
    fn display_name_reads_the_host_table_and_keeps_unknown_ids() {
        assert_eq!(super::display_name("gemini-cli"), "gemini-cli");
        assert_eq!(super::display_name("grok"), "Grok Build");
        assert_eq!(super::display_name("codex"), "Codex");
        assert_eq!(super::display_name("other"), "other");
    }
}
