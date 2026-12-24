//! Which of the sessions a guard found are still live, asked of the
//! coordinator by name: every session asked about is answered for, however
//! many others are live.

use crate::ipc::client::{ClientError, call_until, read_all};
use langspan_core::{Command, LivenessStatus, Outcome, State, StatusRecord};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    iter::successors,
    path::Path,
    time::Instant,
};

/// The records that say whether a session is live, in page order.
const KINDS: [&str; 3] = ["session", "session_liveness", "activity"];

/// For each session asked about, and each session it is a subagent of,
/// whether it is live. Only `live_in` and `live_of_all` make one, so that a
/// list made for display, which is cut, cannot decide what a guard protects.
pub(crate) struct Live(BTreeMap<String, bool>);

impl Live {
    /// `session` itself if it is live, otherwise the nearest live session
    /// it is a subagent of. One nobody asked about is a caller's mistake: it
    /// fails a debug build, and in every build it is held for, not let go.
    pub(crate) fn nearest<'a>(&self, session: &'a str) -> Option<&'a str> {
        debug_assert!(
            self.0.contains_key(session),
            "{session} was not asked about"
        );
        self.not_known_ended(session)
    }

    fn not_known_ended<'a>(&self, session: &'a str) -> Option<&'a str> {
        lineage(session).find(|name| self.0.get(*name) != Some(&false))
    }

    pub(crate) fn has(&self, session: &str) -> bool {
        self.nearest(session).is_some()
    }

    #[cfg(test)]
    pub(crate) fn of<const N: usize>(sessions: [(&str, bool); N]) -> Self {
        Self(sessions.map(|(name, live)| (name.into(), live)).into())
    }
}

/// `session`, then each session it is a subagent of, nearest first.
fn lineage(session: &str) -> impl Iterator<Item = &str> {
    successors(Some(session), |name| {
        let (parent, _) = name.rsplit_once('.')?;
        parent.contains('.').then_some(parent)
    })
}

/// Which of the sessions `asked` are live in the workspace: registered in
/// it, not ended and not known to have exited.
pub(crate) fn live_in<'a>(
    state_dir: &Path,
    workspace_id: &str,
    asked: impl IntoIterator<Item = &'a str>,
    deadline: Instant,
) -> Result<Live, crate::Error> {
    let names: BTreeSet<&str> = asked.into_iter().flat_map(lineage).collect();
    let state = records_of(&names, |command| {
        let request = crate::protocol::Request::new("read", command);
        Ok(call_until(state_dir, &request, deadline)?.outcome)
    })
    .map_err(|error| format!("coordinator: {error}"))?;
    Ok(judged(&names, &state, workspace_id))
}

pub(crate) fn live_of_all<'a>(
    every_record: &State,
    workspace_id: &str,
    asked: impl IntoIterator<Item = &'a str>,
) -> Live {
    let names = asked.into_iter().flat_map(lineage).collect();
    judged(&names, every_record, workspace_id)
}

fn judged(names: &BTreeSet<&str>, state: &State, workspace_id: &str) -> Live {
    let live = |name: &str| {
        let (session, activity) = (state.sessions().get(name), state.activity().get(name));
        let process = state.session_liveness().get(name);
        session.is_some_and(|session| session.workspace_id == workspace_id)
            && activity.is_none_or(|activity| !activity.ended)
            && process.is_none_or(|process| process.status != LivenessStatus::Exited)
    };
    Live(names.iter().map(|n| ((*n).into(), live(n))).collect())
}

/// The records of `names` that tell whether they are live. Each question
/// starts at the next record no page has covered yet, so what is read
/// follows the sessions asked about, not the length of the history.
fn records_of(
    names: &BTreeSet<&str>,
    mut ask: impl FnMut(Command) -> Result<Outcome, ClientError>,
) -> Result<State, ClientError> {
    let of_kind = |kind| names.iter().map(move |name| (kind, *name));
    let mut left: VecDeque<(&str, &str)> = KINDS.into_iter().flat_map(of_kind).collect();
    if left.is_empty() {
        return Ok(State::default());
    }
    let mut inside_a_record = false;
    read_all(|resumed| {
        let command = match left.front() {
            Some((kind, name)) if !inside_a_record => Command::StatusRecords {
                after: Some(format!("{kind}:0+0+0:{name}")),
                page_bytes: None,
            },
            _ => resumed,
        };
        let mut outcome = ask(command)?;
        if let Outcome::StatusRecords { records, next } = &mut outcome {
            inside_a_record =
                matches!(records.last(), Some(StatusRecord::Part { last: false, .. }));
            if !inside_a_record {
                drop_covered(&mut left, next.as_deref());
                if left.is_empty() {
                    *next = None;
                }
            }
        }
        Ok(outcome)
    })
}

/// The process of each session, of every workspace, that is not known to
/// have exited.
pub(crate) fn processes(
    state_dir: &Path,
    deadline: Instant,
) -> Result<Vec<(String, u32)>, ClientError> {
    const FROM: &str = "session_liveness:";
    let mut first = Some(format!("{FROM}0+0+0:"));
    let state = read_all(|resumed| {
        let command = first
            .take()
            .map_or(resumed, |after| Command::StatusRecords {
                after: Some(after),
                page_bytes: None,
            });
        let request = crate::protocol::Request::new("read", command);
        let mut outcome = call_until(state_dir, &request, deadline)?.outcome;
        if let Outcome::StatusRecords { next, .. } = &mut outcome {
            next.take_if(|next| !next.starts_with(FROM));
        }
        Ok(outcome)
    })?;
    let seen = state.session_liveness().values();
    let running = seen.filter(|seen| seen.status != LivenessStatus::Exited);
    Ok(running
        .map(|seen| (seen.session_id.clone(), seen.process.pid))
        .collect())
}

/// Drop from `left` the record just asked for and those up to `next`, where
/// the page ended.
fn drop_covered(left: &mut VecDeque<(&str, &str)>, next: Option<&str>) {
    let asked = left.pop_front().map(|(kind, _)| kind);
    let Some((kind, position)) = next.and_then(|next| next.split_once(':')) else {
        return left.clear();
    };
    let key = position.split_once(':').map_or("", |(_, key)| key);
    while (left.front()).is_some_and(|(k, name)| Some(*k) == asked && (*k != kind || *name <= key))
    {
        left.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{
        ProcessIdentity, Session, SessionActivity, SessionLiveness, status_records,
    };

    const HERE: &str = "work";

    fn id(n: usize) -> String {
        format!("claude-code.s{n:04}")
    }

    /// Add the three records of session `key` to `state`.
    fn add(state: &mut State, key: &str, workspace_id: &str, exited: bool, ended: bool) {
        let session_id = || key.to_owned();
        let session = Session {
            session_id: session_id(),
            last_contact_wall_ms: 0,
            contact_origin_ms: None,
            workspace_id: workspace_id.into(),
            generation: 1,
            parent: None,
            headless: false,
        };
        let liveness = SessionLiveness {
            session_id: session_id(),
            process: ProcessIdentity {
                pid: 1,
                start_token: "start".into(),
            },
            status: if exited {
                LivenessStatus::Exited
            } else {
                LivenessStatus::Alive
            },
            observed_at_ms: 0,
            generation: 1,
        };
        let activity = SessionActivity {
            session_id: session_id(),
            ended,
            ..SessionActivity::default()
        };
        let key = session_id;
        for record in [
            StatusRecord::Session {
                key: key(),
                session,
            },
            StatusRecord::SessionLiveness {
                key: key(),
                liveness,
            },
            StatusRecord::Activity {
                key: key(),
                activity,
            },
        ] {
            record.apply(state).unwrap();
        }
    }

    /// 1,000 sessions of `HERE`: every third has ended, every fifth has
    /// exited, and every seventh is another workspace's.
    fn thousand() -> State {
        let mut state = State::default();
        for n in 0..1000 {
            let workspace = if n % 7 == 0 { "other" } else { HERE };
            add(&mut state, &id(n), workspace, n % 5 == 0, n % 3 == 0);
        }
        state
    }

    /// Who of `asked` is live by pages of `size` records, and the number of
    /// questions that took.
    fn live_of(state: &State, asked: &[String], size: usize) -> (Live, usize) {
        let names: BTreeSet<&str> = asked.iter().flat_map(|name| lineage(name)).collect();
        let mut questions = 0;
        let read = records_of(&names, |command| {
            questions += 1;
            let Command::StatusRecords { after, .. } = command else {
                panic!("{command:?}");
            };
            let (_, mut rest) = status_records(state, after.as_deref()).unwrap();
            let page: Vec<_> = rest.by_ref().take(size).collect();
            let next = page.last().map(|(at, _)| at.after());
            Ok(Outcome::StatusRecords {
                next: next.filter(|_| rest.next().is_some()),
                records: page.into_iter().map(|(_, record)| record).collect(),
            })
        });
        (judged(&names, &read.unwrap(), HERE), questions)
    }

    #[test]
    fn every_session_asked_about_is_answered_whatever_the_page_size() {
        let state = thousand();
        let asked: Vec<String> = (0..1000).step_by(9).chain([998, 999]).map(id).collect();
        for size in [1, 2, 7, 100, 5000] {
            let (live, _) = live_of(&state, &asked, size);
            for name in &asked {
                let n: usize = name.trim_start_matches("claude-code.s").parse().unwrap();
                let expected = [7, 5, 3].iter().all(|by| !n.is_multiple_of(*by));
                assert_eq!(live.has(name), expected, "{name} by pages of {size}");
            }
        }
    }

    /// The cost follows the sessions asked about: three questions for one,
    /// and no question for a record a page has already covered.
    #[test]
    fn a_page_is_not_asked_for_twice_and_no_session_costs_nothing() {
        let state = thousand();
        assert_eq!(live_of(&state, &[], 100).1, 0);
        assert_eq!(live_of(&state, &[id(1)], 100).1, 3);
        let near: Vec<String> = (100..200).map(id).collect();
        assert_eq!(live_of(&state, &near, 100).1, 3);
        assert_eq!(live_of(&state, &[id(1), id(900)], 100).1, 6);
    }

    #[test]
    fn a_subagent_is_live_while_a_session_above_it_is() {
        let state = thousand();
        let agent = format!("{}.agent.inner", id(1));
        let of_ended = format!("{}.agent", id(3));
        let unknown = "claude-code.nobody".to_owned();
        let asked = [agent.clone(), of_ended.clone(), unknown.clone()];
        let (live, _) = live_of(&state, &asked, 100);
        assert_eq!(live.nearest(&agent), Some(id(1).as_str()));
        assert_eq!(live.nearest(&of_ended), None);
        assert!(!live.has(&unknown));
    }

    #[test]
    fn a_session_nobody_asked_about_counts_as_live_and_fails_a_debug_build() {
        let live = Live::of([("claude-code.ended", false)]);
        assert_eq!(live.not_known_ended("claude-code.ended"), None);
        for unasked in ["claude-code.other", "claude-code.other.agent"] {
            assert_eq!(live.not_known_ended(unasked), Some(unasked));
            let asked = std::panic::catch_unwind(|| live.has(unasked));
            assert_eq!(asked.ok(), (!cfg!(debug_assertions)).then_some(true));
        }
    }

    /// Every record comes in two parts, as one too large for a page does,
    /// and the names hold the character that separates a cursor's fields.
    #[test]
    fn a_record_in_parts_is_joined_and_a_colon_in_a_name_is_part_of_it() {
        let mut state = State::default();
        let (ended, live, exited) = ("claude-code.a:1", "claude-code.a:2", "claude-code.a:2:3");
        add(&mut state, ended, HERE, false, true);
        add(&mut state, live, HERE, false, false);
        add(&mut state, exited, HERE, true, false);
        let names = BTreeSet::from([ended, live, exited]);
        let read = records_of(&names, |command| {
            let Command::StatusRecords { after, .. } = command else {
                panic!("{command:?}");
            };
            let (resume, mut rest) = status_records(&state, after.as_deref()).unwrap();
            let (at, record) = rest.next().unwrap();
            let text = serde_json::to_string(&record).unwrap();
            let offset = resume.map_or(0, |(_, point)| point.offset);
            let half = text.len() / 2;
            let (end, last) = if offset == 0 {
                (half, false)
            } else {
                (text.len(), true)
            };
            let after = last.then(|| rest.next().map(|_| at.after()));
            Ok(Outcome::StatusRecords {
                records: vec![StatusRecord::Part {
                    text: text[offset..end].into(),
                    offset: offset as u64,
                    last,
                }],
                next: after.unwrap_or_else(|| Some(at.within(half, 1))),
            })
        });
        let judged = judged(&names, &read.unwrap(), HERE);
        let answers = [ended, live, exited].map(|name| judged.has(name));
        assert_eq!(answers, [false, true, false]);
    }

    /// A question that fails, whichever it is, gives no answer at all: a
    /// guard must not read it as nobody being live.
    #[test]
    fn a_question_that_fails_is_an_error_and_not_an_empty_answer() {
        let empty = || Outcome::StatusRecords {
            records: Vec::new(),
            next: Some("lease:0:x".into()),
        };
        for failing in 1..=3 {
            for refused in [false, true] {
                let mut questions = 0;
                let read = records_of(&BTreeSet::from(["claude-code.a"]), |_| {
                    questions += 1;
                    match (questions == failing, refused) {
                        (false, _) => Ok(empty()),
                        (true, false) => Err(ClientError::Unavailable("gone".into())),
                        (true, true) => Ok(Outcome::Error {
                            code: "internal".into(),
                            message: "no".into(),
                        }),
                    }
                });
                assert!(read.is_err(), "question {failing}, refused: {refused}");
                assert_eq!(questions, failing);
            }
        }
    }
}
