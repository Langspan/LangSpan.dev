//! The coordinator log's figures. Each event is placed on the wall clock
//! through the newest `clock_anchored` row before it, as the Live view
//! places it; an event before any anchor has no wall time and is counted as
//! undated. The log is folded once, in seq order, so a later request reads
//! only the events recorded since.

use std::collections::{BTreeMap, HashMap};

use langspan_core::{ClockAnchor, Event, RecordedEvent, SourceOrigin};
use serde_json::{Value, json};

use super::windows::Span;

/// How long a session counts as working after a tool step: the Live view's
/// `WORKING_MS`.
pub(super) const WORKING_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, Default)]
struct Refusal {
    at: u64,
    settled: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Log {
    /// The last seq folded in.
    pub(crate) next: u64,
    pub(super) events: u64,
    pub(super) undated: u64,
    anchor: Option<ClockAnchor>,
    /// The wall time of the newest timed event folded in, or of the newest
    /// anchor: where an event recorded without a time is placed.
    latest: Option<u64>,
    refusals: Vec<Refusal>,
    pub(super) kinds: BTreeMap<&'static str, u64>,
    /// Refusals not yet followed by a lease, by session and path.
    open: HashMap<(String, String), Vec<usize>>,
    /// Each notice's time and whether files depend on it, by notice ID.
    notices: BTreeMap<String, (u64, bool)>,
    briefings: Vec<u64>,
    messages: Vec<u64>,
    /// Each session's tool steps.
    steps: BTreeMap<String, Vec<u64>>,
    /// The issue each session's latest prompt names, when it names one.
    issues: HashMap<String, u64>,
}

impl Log {
    fn wall(&mut self, at_ms: u64) -> Option<u64> {
        let wall = self.anchor.map(|anchor| anchor.wall(at_ms));
        self.undated += u64::from(wall.is_none());
        self.latest = wall.or(self.latest);
        wall
    }

    fn step(&mut self, session: &str, at_ms: u64) {
        if let Some(at) = self.wall(at_ms) {
            self.steps.entry(session.to_owned()).or_default().push(at);
        }
    }

    pub(crate) fn add(&mut self, recorded: &RecordedEvent) {
        self.next = self.next.max(recorded.seq);
        self.events += 1;
        match &recorded.event {
            Event::ClockAnchored { anchor } => {
                self.anchor = Some(*anchor);
                self.latest = Some(anchor.wall_ms);
            }
            Event::WriteRefused {
                session_id,
                kind,
                paths,
                at_ms,
                ..
            } => {
                self.step(session_id, *at_ms);
                let Some(at) = self.anchor.map(|anchor| anchor.wall(*at_ms)) else {
                    return;
                };
                *self.kinds.entry(kind.name()).or_default() += 1;
                for path in paths {
                    let key = (session_id.clone(), path.clone());
                    self.open.entry(key).or_default().push(self.refusals.len());
                }
                self.refusals.push(Refusal { at, settled: false });
            }
            // A refused session that later holds one of the paths wrote it.
            Event::LeaseGranted { lease } => {
                for path in &lease.paths {
                    let key = (lease.session_id.clone(), path.clone());
                    for index in self.open.remove(&key).unwrap_or_default() {
                        if let Some(refusal) = self.refusals.get_mut(index) {
                            refusal.settled = true;
                        }
                    }
                }
            }
            Event::InterfaceChanged { notice } => {
                if let Some(at) = self.wall(notice.at_ms) {
                    let depended = !notice.dependents.is_empty() || !notice.elsewhere.is_empty();
                    self.notices
                        .insert(notice.notice_id.clone(), (at, depended));
                }
            }
            Event::InterfaceDependentsFound {
                notice_id, files, ..
            } if !files.is_empty() => {
                if let Some((_, depended)) = self.notices.get_mut(notice_id) {
                    *depended = true;
                }
            }
            Event::BriefingDelivered {
                told_at_ms: Some(at_ms),
                ..
            } => {
                if let Some(at) = self.wall(*at_ms) {
                    self.briefings.push(at);
                }
            }
            // Recorded by a coordinator from before briefing memory (issue
            // #222), with no time and no told items. A later one without a
            // time but with items confirms or forgets what was told.
            Event::BriefingDelivered {
                told_at_ms: None,
                told,
                ..
            } if told.is_empty() => match self.latest {
                Some(at) => self.briefings.push(at),
                None => self.undated += 1,
            },
            Event::MessageSent {
                at_ms: Some(at_ms), ..
            } => {
                if let Some(at) = self.wall(*at_ms) {
                    self.messages.push(at);
                }
            }
            Event::OperationObserved { observation } => {
                self.step(&observation.session_id, observation.observed_at_ms);
            }
            // The work a session is on (issue #741), from its owner's words.
            Event::SessionPrompted {
                session_id,
                summary,
                ..
            } => {
                match super::wip::issue_named(summary) {
                    Some(issue) => self.issues.insert(session_id.clone(), issue),
                    None => self.issues.remove(session_id),
                };
            }
            Event::SourceObserved {
                session_id,
                origin: SourceOrigin::Read,
                at_ms,
                ..
            } => {
                self.step(session_id, *at_ms);
            }
            _ => {}
        }
    }

    /// Sorts each session's steps, which a daemon restart can leave out of
    /// order, before `figures` reads them.
    pub(super) fn settle(&mut self) {
        for steps in self.steps.values_mut() {
            steps.sort_unstable();
        }
    }

    /// The sessions working at `now_ms`, `WORKING_MS` after their last tool
    /// step, each with the issue its latest prompt named; `settle` first.
    pub(super) fn working(&self, now_ms: u64) -> Vec<Option<u64>> {
        let now = |at: &u64| *at <= now_ms && now_ms < at + WORKING_MS;
        let working = self
            .steps
            .iter()
            .filter(|(_, steps)| steps.last().is_some_and(now));
        working
            .map(|(session, _)| self.issues.get(session).copied())
            .collect()
    }

    /// The figures for one span; `settle` first.
    pub(super) fn figures(&self, span: Span) -> Value {
        let count = |times: &[u64]| times.iter().filter(|at| span.holds(**at)).count();
        let refused: Vec<&Refusal> = self.refusals.iter().filter(|r| span.holds(r.at)).collect();
        let notices = self.notices.values().filter(|(at, _)| span.holds(*at));
        let (mut agents, mut working) = (0, 0);
        for steps in self.steps.values() {
            let time = working_time(steps, span);
            agents += u64::from(time > 0);
            working += time;
        }
        let at_once = (span.to > span.from).then(|| {
            let length = span.to - span.from;
            let tenths = (working * 10 + length / 2) / length;
            tenths as f64 / 10.0
        });
        json!({
            "refused": refused.len(),
            "settled": refused.iter().filter(|r| r.settled).count(),
            "iface": notices.clone().filter(|(_, depended)| *depended).count(),
            "iface_all": notices.count(),
            "briefings": count(&self.briefings),
            "messages": count(&self.messages),
            "agents": agents,
            "conc": at_once,
        })
    }
}

/// How long, within `span`, the session counted as working: `WORKING_MS`
/// after each of its sorted `steps`, overlaps counted once.
fn working_time(steps: &[u64], span: Span) -> u64 {
    let first = steps.partition_point(|at| at + WORKING_MS <= span.from);
    let (mut total, mut reached) = (0, span.from);
    for at in steps.iter().skip(first).take_while(|at| **at < span.to) {
        let start = (*at).max(reached);
        let end = (at + WORKING_MS).min(span.to);
        total += end.saturating_sub(start);
        reached = reached.max(end);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(events: &[Value]) -> Log {
        let mut log = Log::default();
        for (seq, event) in (1..).zip(events) {
            let event = serde_json::from_value(event.clone()).unwrap();
            log.add(&RecordedEvent { seq, event });
        }
        log.settle();
        log
    }

    fn anchor(generation: u64, clock_ms: u64, wall_ms: u64) -> Value {
        json!({"type": "clock_anchored", "anchor":
            {"generation": generation, "clock_ms": clock_ms, "wall_ms": wall_ms}})
    }

    fn refused(session: &str, path: &str, at_ms: u64) -> Value {
        json!({"type": "write_refused", "session_id": session, "workspace_id": "w",
            "kind": "stale_base", "paths": [path], "at_ms": at_ms, "generation": 1})
    }

    fn lease(session: &str, path: &str) -> Value {
        json!({"type": "lease_granted", "lease": {"lease_id": "l", "session_id": session,
            "workspace_id": "w", "paths": [path], "generation": 1, "expires_at_ms": 0,
            "status": "active"}})
    }

    fn notice(id: &str, at_ms: u64, dependents: &[&str]) -> Value {
        json!({"type": "interface_changed", "notice": {"notice_id": id, "workspace_id": "w",
            "path": "a.rs", "changes": [], "dependents": dependents, "by_session": null,
            "at_ms": at_ms, "generation": 1}})
    }

    const SPAN: Span = Span {
        from: 1_000_000,
        to: 1_000_000 + 4 * 3_600_000,
    };

    /// Wall time is the newest anchor before the event plus its clock's
    /// difference, as the Live view does; an event before any anchor is
    /// undated, and a restart's anchor places what follows it.
    #[test]
    fn events_are_placed_by_the_newest_anchor_before_them() {
        let log = log(&[
            refused("early", "a.rs", 5),
            anchor(1, 100, SPAN.from - 100),
            refused("s1", "a.rs", 200),
            anchor(2, 0, SPAN.to),
            refused("s2", "a.rs", 10),
        ]);
        assert_eq!(log.undated, 1);
        assert_eq!(
            log.figures(SPAN)["refused"],
            1,
            "only the one at from + 100"
        );
        let after = Span {
            from: SPAN.to,
            to: SPAN.to + 100,
        };
        assert_eq!(log.figures(after)["refused"], 1);
        assert_eq!(log.kinds.get("stale_base"), Some(&2));
    }

    /// A refusal counts as completed when the same session later holds one
    /// of its paths; another session's lease, or one before it, does not.
    #[test]
    fn a_refusal_is_completed_only_by_a_later_lease_of_the_same_session() {
        let log = log(&[
            anchor(1, 0, SPAN.from),
            lease("s1", "a.rs"),
            refused("s1", "a.rs", 1),
            refused("s2", "c.rs", 2),
            refused("s3", "b.rs", 3),
            // Another path of the same session, and the same path of another.
            lease("s2", "b.rs"),
            lease("s4", "c.rs"),
            lease("s3", "b.rs"),
            lease("s3", "b.rs"),
        ]);
        let figures = log.figures(SPAN);
        assert_eq!(
            (figures["refused"].as_u64(), figures["settled"].as_u64()),
            (Some(3), Some(1))
        );
    }

    #[test]
    fn notices_count_with_dependents_here_or_in_other_worktrees() {
        let found = json!({"type": "interface_dependents_found", "notice_workspace_id": "w",
            "notice_id": "n2", "files": [{"workspace_id": "x", "path": "b.rs"}]});
        let log = log(&[
            anchor(1, 0, SPAN.from),
            notice("n1", 1, &["b.rs"]),
            notice("n2", 2, &[]),
            notice("n3", 3, &[]),
            found,
            json!({"type": "briefing_delivered", "session_id": "s", "signature": "x",
                "told_at_ms": 4}),
            // A hook confirming what it placed records the delivery again.
            json!({"type": "briefing_delivered", "session_id": "s", "signature": "x",
                "told": [1, 2]}),
        ]);
        let figures = log.figures(SPAN);
        assert_eq!(figures["iface"], 2);
        assert_eq!(figures["iface_all"], 3);
        assert_eq!(
            figures["briefings"], 1,
            "a confirmation is not a second briefing"
        );
    }

    /// A coordinator from before briefing memory (issue #222) recorded each
    /// delivery with only its signature, no time: it is placed at the newest
    /// timed event before it, which the single writer appended first. One
    /// after a restart's anchor and before any other time is at the anchor.
    #[test]
    fn a_delivery_without_a_time_is_placed_by_the_event_before_it() {
        let old = |session: &str| json!({"type": "briefing_delivered", "session_id": session, "signature": "x"});
        let read = |at_ms: u64| {
            json!({"type": "source_observed", "session_id": "s", "files": [],
                "origin": "read", "at_ms": at_ms, "generation": 1})
        };
        let log = log(&[
            old("before-any-anchor"),
            anchor(1, 0, SPAN.from),
            old("at-the-anchor"),
            read(20),
            old("after-the-read"),
            old("and-another"),
            anchor(2, 0, SPAN.to),
            old("after-a-restart"),
        ]);
        assert_eq!(log.figures(SPAN)["briefings"], 3);
        let after = Span {
            from: SPAN.to,
            to: SPAN.to + 1,
        };
        assert_eq!(log.figures(after)["briefings"], 1);
        assert_eq!(log.undated, 1, "only the one before any anchor");
    }

    /// Two sessions working the whole first hour of four, with overlapping
    /// steps counted once, are two agents at 0.5 on average.
    #[test]
    fn agents_at_once_is_working_time_over_the_span() {
        let observed = |session: &str, origin: &str, at_ms: u64| {
            json!({"type": "source_observed", "session_id": session, "files": [],
                "origin": origin, "at_ms": at_ms, "generation": 1})
        };
        let read = |session: &str, at_ms: u64| observed(session, "read", at_ms);
        // A version recorded for a write is not a step of its own, as in the Live view.
        let mut events = vec![anchor(1, 0, SPAN.from), observed("s3", "write", 0)];
        for session in ["s1", "s2"] {
            for minute in [0, 5, 10, 20, 30, 40, 50] {
                events.push(read(session, minute * 60_000));
            }
        }
        let log = log(&events);
        let figures = log.figures(SPAN);
        assert_eq!(figures["agents"], 2);
        assert_eq!(figures["conc"], 0.5);
        // Two hours of work over eight is 0.25, rounded to 0.3.
        let longer = Span {
            from: SPAN.from,
            to: SPAN.from + 8 * 3_600_000,
        };
        assert_eq!(log.figures(longer)["conc"], 0.3);
        assert_eq!(
            working_time(&[0, 1], Span { from: 0, to: 5 }),
            5,
            "cut at the span's end"
        );
        assert_eq!(working_time(&[], SPAN), 0);
    }

    /// A session works on the issue its latest prompt names, and only while
    /// its last tool step is under `WORKING_MS` old.
    #[test]
    fn a_working_session_is_on_the_issue_its_latest_prompt_names() {
        let read = |session: &str, at_ms: u64| {
            json!({"type": "source_observed", "session_id": session, "files": [],
                "origin": "read", "at_ms": at_ms, "generation": 1})
        };
        let prompted = |session: &str, summary: &str| {
            json!({"type": "session_prompted", "session_id": session, "summary": summary,
                "at_ms": 0, "generation": 1})
        };
        let log = log(&[
            anchor(1, 0, SPAN.from),
            prompted("a", "Resolve issue #741"),
            prompted("b", "Resolve issue #22"),
            prompted("b", "now something else"),
            prompted("c", "Fix #5"),
            prompted("old", "Resolve issue #1"),
            read("a", 60_000),
            read("b", 60_000),
            read("c", 0),
            read("old", 0),
            read("c", 2 * 60_000),
        ]);
        let now = SPAN.from + WORKING_MS;
        assert_eq!(log.working(now), [Some(741), None, Some(5)]);
        assert_eq!(log.working(SPAN.from + 60_000 + WORKING_MS), [Some(5)]);
        assert!(log.working(SPAN.from - 1).is_empty(), "before every step");
    }
}
