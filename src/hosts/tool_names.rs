//! The MCP server's tool list and the hosts whose hooks can stand in for
//! some of it, kept apart from the server so readers need not depend on it.

/// Every tool the server lists, in alphabetical order, one per line. This is
/// the only place the set of tools is written down: adding a tool means adding
/// its name here, and the tests compare the server's tools with this list by
/// name. Documents do not state how many tools there are.
pub const TOOL_NAMES: &[&str] = &[
    "langspan_admit",
    "langspan_adopt",
    "langspan_ask_to_land",
    "langspan_brief",
    "langspan_commit_mine",
    "langspan_complete",
    "langspan_intent_end",
    "langspan_intent_set",
    "langspan_my_changes",
    "langspan_send_message",
    "langspan_session_register",
    "langspan_show_message",
    "langspan_status",
    "langspan_workspace_register",
];

/// Hosts whose hooks report reliably enough for `--tools hooked`.
/// Antigravity follows once `--tools hooked` is checked there.
pub(crate) const HOOKED_HOSTS: &[&str] =
    &super::vendor::ids_with::<2>(super::vendor::Hooks::Reliable);
