//! Work in progress against the limit (issue #760): at a prompt that names an
//! issue whose `area:` label already holds the work-mix policy's `per_area`
//! other active sessions, the hook says so in one line. Nothing here blocks:
//! the line tells the agent and the person. The limit and the areas come from
//! the file the dashboard writes from the policy and GitHub's labels
//! (`issue_areas`); the hook never runs `gh`, touches the network or reads
//! the policy itself. Without a limit, a named issue or a known area,
//! nothing is said and the coordinator is not asked.
use crate::{
    protocol::Response,
    text::clean,
    work_mix::issue_areas::{self, POLICY_PATH, issue_named},
};
use langspan_core::{Command, MAX_BRIEF_PEERS, Outcome, PeerWork};

/// Sessions named in the line, at most.
const NAMED: usize = 4;
const AREA_LIMIT: usize = 80;

/// The line for `session_id` at a prompt, when `prompt` is one, or `None`.
/// The coordinator is asked for the other sessions only once the cheaper
/// checks passed.
pub(super) fn notice(
    step: &dyn Fn(&str, Command) -> Result<Response, super::Failure>,
    config: &super::Config,
    session_id: &str,
    prompt: Option<&str>,
) -> Option<String> {
    line(config, prompt?, || ask(step, session_id))
}

fn line(
    config: &super::Config,
    prompt: &str,
    peers: impl FnOnce() -> Vec<PeerWork>,
) -> Option<String> {
    let kept = issue_areas::read(&config.state_dir)?;
    let limit = kept.per_area?;
    let own = issue_named(&super::prompt::prompt_summary(prompt)?)?;
    let area = kept.areas.get(&own)?;
    let mut in_area: Vec<String> = peers()
        .iter()
        .filter(|peer| !peer.ended)
        .filter_map(|peer| {
            let text = peer.summary.as_deref().or(peer.intent.as_deref())?;
            let issue = issue_named(text)?;
            (kept.areas.get(&issue)? == area).then(|| peer.session_id.clone())
        })
        .collect();
    in_area.sort();
    in_area.dedup();
    if (in_area.len() as u64) < limit {
        return None;
    }
    let named: Vec<String> = in_area
        .iter()
        .take(NAMED)
        .map(|id| clean(id, 160))
        .collect();
    let more = in_area.len() - named.len();
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    Some(format!(
        "Work in progress: area \"{}\" already has {} other active session(s), at its limit of {limit} per area: {}{more}. Source: {POLICY_PATH} and GitHub's labels as the dashboard last read them. This is a notice, not a block.",
        clean(area, AREA_LIMIT),
        in_area.len(),
        named.join(", "),
    ))
}

/// The peers of `session_id`, asked of the coordinator without delivering.
fn ask(
    step: &dyn Fn(&str, Command) -> Result<Response, super::Failure>,
    session_id: &str,
) -> Vec<PeerWork> {
    let asked = Command::Brief {
        session_id: session_id.to_owned(),
        max_peers: MAX_BRIEF_PEERS,
        deliver: false,
        mid_turn: false,
        left: Vec::new(),
        recent: false,
        recent_window_ms: None,
        mcp: false,
        changes_only: false,
        confirm: false,
        confirm_messages: false,
        confirm_inflight: false,
        remote_messages: false,
    };
    match step("brief-wip", asked) {
        Ok(Response {
            outcome: Outcome::Briefing { briefing },
            ..
        }) => briefing.peers,
        _ => Vec::new(),
    }
}
