//! Which tools the server lists, and whether the host's hooks report.

use crate::hosts::tool_names::{HOOKED_HOSTS, TOOL_NAMES};

/// The tools `--tools hooked` leaves out of the list while the host's hooks
/// report: the hooks call them for the agent (roadmap I11, ADR 0018). Each
/// still answers when called by name.
pub const HIDDEN_WHEN_HOOKED: &[&str] = &[
    "langspan_admit",
    "langspan_complete",
    "langspan_session_register",
    "langspan_workspace_register",
];

const WCP_TOOLS: [&str; 6] = [
    "langspan_activity",
    "langspan_admit",
    "langspan_complete",
    "langspan_handoff",
    "langspan_session_register",
    "langspan_workspace_register",
];

/// How long without a hook event from this host before the whole list is
/// shown again.
pub const HOOK_QUIET_MS: u64 = 10 * 60 * 1000;

/// The quiet period: `HOOK_QUIET_MS`, or for tests only
/// `LANGSPAN_TEST_HOOK_QUIET_MS`, between 1 second and `HOOK_QUIET_MS`, so a
/// test can see the list come back without waiting ten minutes. Not a
/// setting: it is undocumented for users and can only shorten the period.
pub(super) fn quiet_ms() -> u64 {
    crate::text::test_setting::var("LANGSPAN_TEST_HOOK_QUIET_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map_or(HOOK_QUIET_MS, |ms| ms.clamp(1_000, HOOK_QUIET_MS))
}

/// How often a hooked server asks the daemon: a hundredth of the quiet
/// period, 6 seconds for ten minutes, and never more often than every 50 ms.
pub(super) fn poll_interval(quiet_ms: u64) -> std::time::Duration {
    std::time::Duration::from_millis((quiet_ms / 100).clamp(50, 10_000))
}

/// Which tools `langspan mcp` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolList {
    /// Every tool, always. The default.
    All,
    /// None: another LangSpan server already lists them in this host.
    Nothing,
    Wcp,
    /// Every tool except [`HIDDEN_WHEN_HOOKED`] while `host`'s hooks report
    /// for the workspace the server was started in.
    Hooked {
        host: String,
    },
}

impl ToolList {
    pub(super) fn lists(&self, name: &str, hooks_reporting: bool) -> bool {
        match self {
            Self::All => true,
            Self::Nothing => false,
            Self::Wcp => WCP_TOOLS.contains(&name),
            Self::Hooked { .. } => !hooks_reporting || !HIDDEN_WHEN_HOOKED.contains(&name),
        }
    }

    /// The list `--tools` and `--host` ask for, or why they cannot be used.
    pub fn parse(tools: Option<&str>, host: Option<&str>) -> Result<Self, String> {
        match (tools.unwrap_or("all"), host) {
            ("all", None) => Ok(Self::All),
            ("wcp", None) => Ok(Self::Wcp),
            ("all" | "wcp", Some(_)) => Err("--host is valid only with --tools hooked".into()),
            ("hooked", Some(host)) if HOOKED_HOSTS.contains(&host) => Ok(Self::Hooked {
                host: host.to_owned(),
            }),
            ("hooked", Some(host)) => Err(format!(
                "--tools hooked is for claude-code and codex, whose hooks report reliably; not {host:?}"
            )),
            ("hooked", None) => Err(
                "--tools hooked needs --host claude-code or --host codex: the list is shortened only while that host's hooks report"
                    .into(),
            ),
            (other, _) => Err(format!("--tools takes all, hooked or wcp, not {other:?}")),
        }
    }
}

/// Whether `host`'s hooks have reported, within `quiet_ms` of `now_ms`, for
/// the workspace that holds `cwd`, in the daemon's current generation. The
/// workspace is the registered one whose root is the deepest ancestor of (or
/// equal to) `cwd`. Any hook run counts: an edit observed after a tool call,
/// a prompt, or a recorded hook run (`SessionSeen`) from a session that only
/// reads or runs commands. Sessions are told apart by
/// host through the prefix of their ID (`claude-code.`, `codex.`). Anything
/// not known answers `false`, so every tool is listed.
pub fn hooks_reporting(
    state: &langspan_core::State,
    host: &str,
    cwd: &std::path::Path,
    now_ms: u64,
    quiet_ms: u64,
) -> bool {
    let (mut deepest, mut here) = (None, Vec::new());
    for workspace in state.workspaces().values() {
        let root = std::path::Path::new(&workspace.root);
        if !cwd.starts_with(root) {
            continue;
        }
        let depth = root.components().count();
        if deepest.is_none_or(|d| depth > d) {
            deepest = Some(depth);
            here.clear();
        }
        if deepest == Some(depth) {
            here.push(workspace.workspace_id.as_str());
        }
    }
    state.sessions().values().any(|session| {
        session.generation == state.generation()
            && here.contains(&session.workspace_id.as_str())
            && session
                .session_id
                .split_once('.')
                .is_some_and(|(prefix, _)| prefix == host)
            && state
                .activity()
                .get(&session.session_id)
                .is_some_and(|activity| {
                    activity.generation == state.generation()
                        && activity.last_seen_ms() > 0
                        && now_ms.saturating_sub(activity.last_seen_ms()) < quiet_ms
                })
    })
}

/// `hooks_reporting` from the bounded status view. A view that left
/// workspaces out to fit a frame may lack the deepest one holding `cwd`
/// (issue #687), so it answers `false` and every tool is listed.
pub(super) fn hooks_reporting_in_view(
    view: &langspan_core::State,
    summary: Option<&langspan_core::StatusSummary>,
    host: &str,
    cwd: &std::path::Path,
    (now_ms, quiet_ms): (u64, u64),
) -> bool {
    let complete = summary.is_none_or(|summary| !summary.omitted.iter().any(|p| p == "workspaces"));
    complete && hooks_reporting(view, host, cwd, now_ms, quiet_ms)
}

/// How the tools a server lists differ from [`TOOL_NAMES`], naming each tool:
/// `Ok` when they are the same set, otherwise an error saying which tools are
/// missing from the server, which are not in the list, and whether the list
/// itself is out of order or repeats a name.
pub fn compare_tool_names<'a>(served: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    use std::collections::BTreeSet;
    let mut problems = Vec::new();
    if let Some((a, b)) = TOOL_NAMES.windows(2).find_map(|pair| match pair {
        [a, b] if a >= b => Some((a, b)),
        _ => None,
    }) {
        problems.push(format!(
            "TOOL_NAMES is not in alphabetical order or repeats a name at {a:?} then {b:?}"
        ));
    }
    let expected: BTreeSet<&str> = TOOL_NAMES.iter().copied().collect();
    let (mut served_set, mut repeated) = (BTreeSet::new(), BTreeSet::new());
    for name in served {
        if !served_set.insert(name) {
            repeated.insert(name);
        }
    }
    let missing: Vec<_> = expected.difference(&served_set).collect();
    let unexpected: Vec<_> = served_set.difference(&expected).collect();
    for (label, list) in [
        ("listed in TOOL_NAMES but not served", &missing),
        (
            "served but not listed in TOOL_NAMES (src/mcp.rs)",
            &unexpected,
        ),
    ] {
        if !list.is_empty() {
            problems.push(format!("{label}: {list:?}"));
        }
    }
    if !repeated.is_empty() {
        problems.push(format!("served more than once: {repeated:?}"));
    }
    problems
        .is_empty()
        .then_some(())
        .ok_or_else(|| problems.join("; "))
}
