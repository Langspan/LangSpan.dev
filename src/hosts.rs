pub(crate) mod port;
pub(crate) mod tool_names;
pub(crate) mod vendor;

pub(crate) const CLAUDE_CODE_SOURCE: &str = langspan_core::CLAUDE_CODE_HOST;
pub(crate) const CODEX_SOURCE: &str = langspan_core::CODEX_HOST;
pub(crate) const ANTIGRAVITY_SOURCE: &str = langspan_core::ANTIGRAVITY_HOST;

pub(crate) const HOST_DIRS: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME"];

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
