//! Each session's recorded work as steps in words, for the terminal's Lanes
//! section: the same reading of the event feed as the web Live view's cards
//! (`kindOf` and `model` in `dashboard-live.js`), without its layout.

use langspan_core::{DashboardEvent, RefusalKind, SourceOrigin, ToolResult};
use std::collections::HashMap;

/// Steps of one kind in a row this close together share a card, as on the web.
const MERGE_MS: u64 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Read,
    Edit,
    Command,
    Held,
    /// An edit that saved a held file: after re-reading it, or on retry.
    Saved {
        reread: bool,
    },
    Sent,
    Got,
}

/// One merged run of steps of one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) step: Step,
    /// Wall-clock milliseconds of its first and last step.
    pub(crate) first_ms: u64,
    pub(crate) last_ms: u64,
    pub(crate) count: u32,
    pub(crate) paths: Vec<String>,
    /// A read of a file this session was held on.
    pub(crate) again: bool,
    pub(crate) refusal: Option<RefusalKind>,
    /// For a held write: the lane of the session holding the file.
    pub(crate) peer: Option<usize>,
    pub(crate) seq: u64,
}

impl Card {
    /// What happened, in the web view's words.
    pub(crate) fn title(&self) -> &'static str {
        match self.step {
            Step::Read if self.again => "Read again",
            Step::Read => "Read",
            Step::Edit => "Edited",
            Step::Command => "Ran a command",
            Step::Held if self.refusal == Some(RefusalKind::LandingHeld) => "Landing held",
            Step::Held => "Write held",
            Step::Saved { reread: true } => "Saved after re-reading",
            Step::Saved { reread: false } => "Saved on retry",
            Step::Sent => "Sent a message",
            Step::Got => "Got a message",
        }
    }

    /// Why a write was held, as the web view says it.
    pub(crate) fn why(&self) -> Option<&'static str> {
        (self.step == Step::Held).then_some(match self.refusal {
            Some(RefusalKind::StaleBase) => "changed since this agent read it",
            Some(RefusalKind::UnreadLines) => "lines another agent wrote, not read yet",
            Some(RefusalKind::Conflict) => "another agent is editing it",
            Some(RefusalKind::CommitHeld) => "the commit would take another agent’s changes",
            Some(RefusalKind::LandingHeld) => "the integration branch is red; only its fix lands",
            _ => "held by LangSpan",
        })
    }
}

/// One session's lane, named by its branch or workspace, never its task line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lane {
    pub(crate) session: String,
    pub(crate) name: String,
    pub(crate) agent: String,
    pub(crate) cards: Vec<Card>,
}

fn kind(e: &DashboardEvent, edits: fn(&str) -> bool) -> Option<Step> {
    e.at_ms?;
    e.session_id.as_ref()?;
    match e.kind.as_str() {
        "write_refused" => Some(Step::Held),
        "message_sent" => e.message_id.as_ref().map(|_| Step::Sent),
        "message_acknowledged" => e.message_id.as_ref().map(|_| Step::Got),
        "source_observed" if e.origin == Some(SourceOrigin::Read) && !e.paths.is_empty() => {
            Some(Step::Read)
        }
        "operation_observed" if e.result == Some(ToolResult::Succeeded) => {
            match e.tool.as_deref() {
                Some(tool) if edits(tool) => (!e.paths.is_empty()).then_some(Step::Edit),
                _ => Some(Step::Command),
            }
        }
        _ => None,
    }
}

/// A host's name as people know it.
pub(crate) fn agent(host: &str) -> String {
    match host {
        "claude-code" => "Claude Code".into(),
        "codex" => "Codex".into(),
        "cursor" => "Cursor".into(),
        "antigravity" => "Antigravity".into(),
        "gemini-cli" => "Gemini CLI".into(),
        other => other.into(),
    }
}

/// The lanes of the sessions with timed work in `events`, in order of their
/// first step. `wall` turns an event's daemon time into wall-clock time, or
/// gives `None` when no clock anchor of its run is known. `names` gives each
/// session's branch or workspace and host, from the coordinator's rows.
/// `edits` says whether a host tool changes files; any other succeeded tool
/// is a command.
pub(crate) fn lanes(
    events: &[DashboardEvent],
    edits: fn(&str) -> bool,
    wall: impl Fn(&DashboardEvent) -> Option<u64>,
    names: &HashMap<String, (String, String)>,
) -> Vec<Lane> {
    let mut lanes: Vec<Lane> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    // Per lane: held paths, and whether each was read again since.
    let mut open: Vec<HashMap<String, bool>> = Vec::new();
    let mut held: Vec<(usize, usize, String)> = Vec::new();
    for e in events {
        let (Some(mut step), Some(session), Some(at)) = (kind(e, edits), &e.session_id, wall(e))
        else {
            continue;
        };
        let l = *index.entry(session.clone()).or_insert_with(|| {
            let (name, host) = names.get(session).cloned().unwrap_or_else(|| {
                let host = session.split('.').next().unwrap_or_default().to_owned();
                (format!("{} session", agent(&host)), host)
            });
            lanes.push(Lane {
                session: session.clone(),
                name,
                agent: agent(&host),
                cards: Vec::new(),
            });
            open.push(HashMap::new());
            lanes.len() - 1
        });
        let (Some(lane), Some(open)) = (lanes.get_mut(l), open.get_mut(l)) else {
            continue;
        };
        let mut again = false;
        if step == Step::Read {
            for path in &e.paths {
                if let Some(reread) = open.get_mut(path) {
                    *reread = true;
                    again = true;
                }
            }
        }
        if step == Step::Edit {
            let holds: Vec<bool> = e.paths.iter().filter_map(|p| open.remove(p)).collect();
            if !holds.is_empty() {
                step = Step::Saved {
                    reread: holds.iter().all(|r| *r),
                };
            }
        }
        if let Some(last) = lane.cards.last_mut()
            && last.step == step
            && at.saturating_sub(last.last_ms) <= MERGE_MS
            && (step == Step::Read || (step == Step::Edit && last.paths == e.paths))
        {
            last.last_ms = at;
            last.count += 1;
            last.again |= again;
            for path in &e.paths {
                if !last.paths.contains(path) {
                    last.paths.push(path.clone());
                }
            }
            continue;
        }
        if step == Step::Held {
            for path in &e.paths {
                open.insert(path.clone(), false);
            }
            if let Some(peer) = &e.peer_session_id {
                held.push((l, lane.cards.len(), peer.clone()));
            }
        }
        lane.cards.push(Card {
            step,
            first_ms: at,
            last_ms: at,
            count: 1,
            paths: e.paths.clone(),
            again,
            refusal: e.refusal,
            peer: None,
            seq: e.seq,
        });
    }
    // A held write names the holder's lane once that session has one.
    for (l, c, peer) in held {
        let peer = index.get(&peer).copied();
        if let Some(card) = lanes.get_mut(l).and_then(|lane| lane.cards.get_mut(c)) {
            card.peer = peer;
        }
    }
    lanes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(seq: u64, kind: &str, session: &str, at: u64, path: &str) -> DashboardEvent {
        let mut e = DashboardEvent::new(
            seq,
            kind,
            Some(session),
            Some("w"),
            Some(at),
            if path.is_empty() {
                vec![]
            } else {
                vec![path.into()]
            },
        );
        if kind == "operation_observed" {
            e.result = Some(ToolResult::Succeeded);
            e.tool = Some(if path.is_empty() { "Bash" } else { "Edit" }.into());
        }
        if kind == "source_observed" {
            e.origin = Some(SourceOrigin::Read);
        }
        e
    }

    #[test]
    fn a_held_write_read_again_and_saved_reads_as_the_web_cards() {
        let mut refused = event(3, "write_refused", "codex.b", 2_000, "a.rs");
        refused.refusal = Some(RefusalKind::Conflict);
        refused.peer_session_id = Some("claude-code.a".into());
        let events = [
            event(1, "operation_observed", "claude-code.a", 1_000, "a.rs"),
            event(2, "operation_observed", "claude-code.a", 1_500, "a.rs"),
            refused,
            event(4, "source_observed", "codex.b", 3_000, "a.rs"),
            event(5, "operation_observed", "codex.b", 4_000, "a.rs"),
            event(6, "operation_observed", "codex.b", 90_000, ""),
            event(7, "session_started", "codex.b", 91_000, ""),
        ];
        let names = HashMap::from([(
            "claude-code.a".to_owned(),
            ("feat/x".to_owned(), "claude-code".to_owned()),
        )]);
        let edits: fn(&str) -> bool = |tool| tool == "Edit";
        let lanes = lanes(&events, edits, |e| e.at_ms, &names);
        let titles: Vec<Vec<&str>> = lanes
            .iter()
            .map(|l| l.cards.iter().map(Card::title).collect())
            .collect();
        assert_eq!(
            titles,
            [
                vec!["Edited"],
                vec![
                    "Write held",
                    "Read again",
                    "Saved after re-reading",
                    "Ran a command"
                ]
            ]
        );
        assert_eq!(
            (lanes[0].name.as_str(), lanes[0].agent.as_str()),
            ("feat/x", "Claude Code")
        );
        assert_eq!(lanes[0].cards[0].count, 2);
        assert_eq!(lanes[1].name, "Codex session");
        assert_eq!(lanes[1].cards[0].peer, Some(0));
        assert_eq!(lanes[1].cards[0].why(), Some("another agent is editing it"));
        assert!(super::lanes(&events, edits, |_| None, &names).is_empty());
    }
}
