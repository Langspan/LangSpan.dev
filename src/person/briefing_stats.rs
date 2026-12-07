//! `langspan briefing stats` and `langspan_briefing_stats` (issue #43,
//! step 1): which briefed files sessions used, derived from the
//! coordinator's event log by the core's `briefing_stats`. Reads only.
//!
//! The log is read in pages through the ordinary socket, keeping only the
//! four kinds of event the figures use, until it ends or `READ_DEADLINE`
//! passes. A log not read to its end is an error, never a partial answer.
//! Nothing here leaves the machine.

use std::path::Path;
use std::time::{Duration, Instant};

use langspan_core::{
    BriefingStats, Command, Event, Outcome, RecordedEvent, WorkspaceId, briefing_stats,
};

use crate::ipc::client;
use crate::protocol::Request;

/// Events per page.
const PAGE: u32 = 1000;
/// How long the whole log may take to read.
const READ_DEADLINE: Duration = Duration::from_secs(30);

/// What the figures use: a session's workspace, its briefed paths, the
/// files it read and wrote, and its end.
fn used(event: &Event) -> bool {
    matches!(
        event,
        Event::SessionRegistered { .. }
            | Event::BriefingDelivered { .. }
            | Event::SourceObserved { .. }
            | Event::SessionEnded { .. }
    )
}

/// The statistics of `workspace_id`, read from the coordinator in
/// `state_dir`.
pub fn ask(state_dir: &Path, workspace_id: &str) -> Result<BriefingStats, crate::Error> {
    let deadline = Instant::now() + READ_DEADLINE;
    let mut kept: Vec<RecordedEvent> = Vec::new();
    let mut after = 0;
    loop {
        let request = Request::new("read", Command::Events { after, limit: PAGE });
        let page = match client::call(state_dir, &request)?.outcome {
            Outcome::Events { events } => events,
            Outcome::Error { code, message } => return Err(format!("{code}: {message}").into()),
            _ => {
                return Err("the coordinator answered with something other than events; restart the daemon after upgrading LangSpan".into());
            }
        };
        let Some(last) = page.last() else { break };
        after = last.seq;
        kept.extend(page.into_iter().filter(|recorded| used(&recorded.event)));
        if Instant::now() >= deadline {
            return Err(
                "the event log took longer than 30 seconds to read; run `langspan compact` to shorten it, then ask again"
                    .into(),
            );
        }
    }
    Ok(briefing_stats(&WorkspaceId::from(workspace_id), &kept))
}

/// The statistics as a person reads them.
#[must_use]
pub fn text(stats: &BriefingStats) -> String {
    let mut lines = vec![format!(
        "Workspace {}: {} ended session(s) were briefed on {} path(s) in all; they read or wrote {} of them.",
        stats.workspace_id, stats.sessions, stats.briefed, stats.used
    )];
    for row in &stats.paths {
        lines.push(format!(
            "  {}: written after read {}, written unread {}, read only {}, unopened {}",
            row.path, row.written_after_read, row.written_unread, row.read_only, row.unopened
        ));
    }
    if stats.omitted_paths > 0 {
        lines.push(format!("  and {} more path(s)", stats.omitted_paths));
    }
    if !stats.unbriefed_writes.is_empty() {
        lines.push("Written by briefed sessions but named in no briefing:".into());
        for write in &stats.unbriefed_writes {
            lines.push(format!("  {}: {} session(s)", write.path, write.sessions));
        }
    }
    lines.push(
        "These count what sessions did after a briefing, not what it caused; none is a time or token saving."
            .into(),
    );
    lines.join("\n")
}
