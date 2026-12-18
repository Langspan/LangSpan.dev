use crate::swarm::*;

struct LeadHandoff<'a> {
    joined: Vec<&'a SwarmMember>,
    starting: Vec<&'a SwarmReservation>,
    can_add: bool,
}

impl LeadHandoff<'_> {
    fn stuck(&self) -> bool {
        self.joined.is_empty() && self.starting.is_empty() && !self.can_add
    }
}

impl Swarm {
    fn lead_handoff(&self, session: &SessionId) -> Option<LeadHandoff<'_>> {
        if !self.running()
            || !self.members.iter().any(|m| {
                m.reservation.lead && m.live() && m.reservation.session_id == session.as_str()
            })
        {
            return None;
        }
        let workers = self
            .members
            .iter()
            .filter(|m| !m.reservation.lead && m.live());
        let mut joined: Vec<_> = workers
            .clone()
            .filter(|m| m.state == SwarmMemberState::Joined)
            .collect();
        joined.sort_by_key(|m| match m.waiting.map(|w| w.kind) {
            Some(WaitKind::Idle) => 0,
            None => 1,
            Some(_) => 2,
        });
        Some(LeadHandoff {
            joined,
            starting: workers
                .filter(|m| m.state != SwarmMemberState::Joined)
                .map(|m| &m.reservation)
                .collect(),
            can_add: !self.headless && add::can_add(self),
        })
    }
}

pub(crate) fn lead_write(
    state: &State,
    session: &Session,
    paths: &[String],
    git_ignored: Option<&[String]>,
) -> Option<Outcome> {
    let git_ignored = git_ignored?;
    let kept: Vec<String> = paths
        .iter()
        .filter(|path| !git_ignored.contains(path))
        .cloned()
        .collect();
    let swarm = live_in(state, &session.workspace_id)?;
    let handoff = swarm
        .lead_handoff(&session.session_id.as_str().into())
        .filter(|h| !h.stuck() && !kept.is_empty())?;
    Some(Outcome::LeadWrite {
        swarm_id: swarm.swarm_id.clone(),
        paths: kept,
        waits: handoff
            .joined
            .iter()
            .filter_map(|m| {
                Some(SwarmWaitingMember {
                    session_id: m.reservation.session_id.clone(),
                    kind: m.waiting?.kind,
                })
            })
            .collect(),
        workers: handoff
            .joined
            .into_iter()
            .map(|m| m.reservation.clone())
            .collect(),
        starting: handoff.starting.into_iter().cloned().collect(),
    })
}

#[cfg(test)]
mod tests {
    use crate::swarm::handoff::*;

    fn member(name: &str, lead: bool, state: SwarmMemberState) -> SwarmMember {
        SwarmMember {
            reservation: SwarmReservation {
                name: name.into(),
                host: CLAUDE_CODE_HOST.into(),
                session_id: format!("claude-code.{name}"),
                lead,
            },
            state,
            joined: None,
            requested: None,
            requested_wall_ms: None,
            unstarted_reason: None,
            exit_reason: None,
            pane: None,
            waiting: None,
        }
    }

    fn waiting(mut m: SwarmMember, kind: WaitKind) -> SwarmMember {
        m.waiting = Some(SwarmWait {
            kind,
            since: Stamp {
                at_ms: 1,
                generation: 1,
            },
            wait_source: WaitSource::Hooks,
        });
        m
    }

    fn swarm(members: Vec<SwarmMember>) -> Swarm {
        Swarm {
            swarm_id: "s1".into(),
            workspace_id: "w".into(),
            members,
            started: Stamp {
                at_ms: 0,
                generation: 1,
            },
            headless: false,
            stopped: false,
            terminal: None,
            ended: None,
            ledger: Vec::new(),
            claim_history_by_task: BTreeMap::new(),
            pending_notices: Vec::new(),
            session_exit_notices: BTreeMap::new(),
            notice_sequence: 0,
            agy_member_by_reserved_id: BTreeMap::new(),
        }
    }

    fn names<'a>(list: impl IntoIterator<Item = &'a SwarmReservation>) -> Vec<String> {
        list.into_iter().map(|r| r.name.clone()).collect()
    }

    fn handoff<'a>(s: &'a Swarm, who: &str) -> Option<LeadHandoff<'a>> {
        s.lead_handoff(&who.into())
    }

    #[test]
    fn the_lead_is_handed_idle_workers_first_and_others_get_nothing() {
        use crate::SwarmMemberState::*;
        let s = swarm(vec![
            member("lead", true, Joined),
            waiting(member("asking", false, Joined), WaitKind::Permission),
            member("busy", false, Joined),
            waiting(member("idle", false, Joined), WaitKind::Idle),
            member("opening", false, Started),
            member("gone", false, Exited),
        ]);
        let to = handoff(&s, "claude-code.lead").unwrap();
        assert_eq!(
            names(to.joined.iter().map(|m| &m.reservation)),
            ["idle", "busy", "asking"]
        );
        assert_eq!(names(to.starting.iter().copied()), ["opening"]);
        assert!(!to.stuck());
        for other in ["claude-code.busy", "claude-code.gone", "claude-code.none"] {
            assert!(handoff(&s, other).is_none(), "{other}");
        }
    }

    #[test]
    fn an_ended_run_or_an_exited_lead_hands_nothing() {
        use crate::SwarmMemberState::*;
        let mut ended = swarm(vec![member("lead", true, Joined)]);
        ended.ended = Some(SwarmEnd {
            reason: SwarmExitReason::LeadEnded,
            summary: None,
            at: ended.started,
        });
        assert!(handoff(&ended, "claude-code.lead").is_none());
        let mut stopped = swarm(vec![member("lead", true, Joined)]);
        stopped.stopped = true;
        assert!(handoff(&stopped, "claude-code.lead").is_none());
        let exited = swarm(vec![member("lead", true, Exited)]);
        assert!(handoff(&exited, "claude-code.lead").is_none());
    }

    #[test]
    fn a_lone_lead_is_stuck_only_when_no_member_can_be_added() {
        use crate::SwarmMemberState::*;
        let alone = swarm(vec![member("lead", true, Joined)]);
        let to = handoff(&alone, "claude-code.lead").unwrap();
        assert!(to.joined.is_empty() && to.can_add && !to.stuck());
        let mut headless = alone;
        headless.headless = true;
        assert!(handoff(&headless, "claude-code.lead").unwrap().stuck());
        let mut members = vec![member("lead", true, Joined)];
        members.extend(
            (1..add::MAX_MEMBERS_OVER_RUN).map(|n| member(&format!("w{n}"), false, Exited)),
        );
        let spent = swarm(members);
        assert!(handoff(&spent, "claude-code.lead").unwrap().stuck());
    }

    #[test]
    fn a_leads_write_is_handed_off_only_for_paths_git_keeps() {
        use crate::SwarmMemberState::*;
        let mut state = State::default();
        state.swarms.insert(
            "s1".into(),
            swarm(vec![
                member("lead", true, Joined),
                member("w", false, Joined),
            ]),
        );
        let lead = Session {
            last_contact_wall_ms: 0,
            contact_origin_ms: None,
            session_id: "claude-code.lead".into(),
            workspace_id: "w".into(),
            generation: 1,
            parent: None,
            headless: false,
        };
        let ignored = vec!["notes.md".to_string()];
        let write = |paths: &[&str], ignored: Option<&[String]>| {
            let paths: Vec<String> = paths.iter().map(|p| (*p).into()).collect();
            lead_write(&state, &lead, &paths, ignored)
        };
        match write(&["a.rs", "notes.md"], Some(&ignored)) {
            Some(Outcome::LeadWrite { paths, workers, .. }) => {
                assert_eq!(paths, ["a.rs"]);
                assert_eq!(names(&workers), ["w"]);
            }
            other => panic!("expected a lead write, got {other:?}"),
        }
        assert!(write(&["notes.md"], Some(&ignored)).is_none());
        assert!(write(&["a.rs"], None).is_none());
    }
}
