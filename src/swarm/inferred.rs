use crate::fs::swarm_call;
use std::path::Path;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Watcher {
    observed: Option<(u64, Duration)>,
    reported: bool,
}

impl Watcher {
    pub(super) fn waiting(
        &mut self,
        host: &str,
        call: Option<u64>,
        now: Duration,
        quiet_seconds: u64,
    ) -> bool {
        let Some(step) = call.filter(|_| host == langspan_core::ANTIGRAVITY_HOST) else {
            self.observed = None;
            return false;
        };
        let (previous, since) = self.observed.get_or_insert((step, now));
        if *previous != step {
            (*previous, *since) = (step, now);
        }
        now.saturating_sub(*since) >= Duration::from_secs(5) && quiet_seconds >= 3
    }
}

pub(super) fn refresh(
    state: &Path,
    swarm: &langspan_core::Swarm,
    terminal: &langspan_core::SwarmTerminal,
    tmux: &crate::tmux::Tmux,
    watchers: &mut std::collections::BTreeMap<String, Watcher>,
) -> Result<(), crate::Error> {
    use langspan_core::{ANTIGRAVITY_HOST, Command, SwarmMemberState, WaitKind};
    let eligible = |m: &&langspan_core::SwarmMember| {
        m.reservation.host == ANTIGRAVITY_HOST && m.state == SwarmMemberState::Joined
    };
    let members = swarm.members.iter().filter(eligible);
    if swarm.stopped || swarm.ended.is_some() || members.clone().next().is_none() {
        return Ok(());
    }
    let swarm_id = &swarm.swarm_id;
    if tmux.control_pid(terminal, swarm_id)? != Some(std::process::id()) {
        return Ok(());
    }
    let times = tmux.pane_output_times(terminal)?;
    let now = Duration::from_millis(crate::time::clock::now_ms());
    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    for member in members {
        let session = &member.reservation.session_id;
        let Some(pane) = &member.pane else { continue };
        let Some(output) = times.get(&pane.pane_id) else {
            continue;
        };
        if tmux.pane_swarm_tag(&pane.pane_id)?.as_deref() != Some(swarm_id) {
            continue;
        }
        let call = swarm_call::open(state, swarm_id, session)?;
        let watcher = watchers.entry(session.clone()).or_default();
        let waiting = watcher.waiting(
            &member.reservation.host,
            call,
            now,
            wall.as_secs().saturating_sub(*output),
        );
        if member.waiting.is_some_and(|w| {
            w.kind != WaitKind::Idle
                && w.wait_source != langspan_core::WaitSource::Inferred
                && !watcher.reported
        }) {
            continue;
        }
        if waiting
            != member
                .waiting
                .is_some_and(|w| w.kind == WaitKind::Permission)
        {
            super::unix::call(
                state,
                Command::ObserveSessionWaiting {
                    session_id: session.clone(),
                    waiting: waiting.then_some(WaitKind::Permission),
                    wait_source: Some("inferred".into()),
                },
                &[swarm_id, session, &wall.as_nanos().to_string()],
            )?;
            watcher.reported = waiting;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{ANTIGRAVITY_HOST, CLAUDE_CODE_HOST, CODEX_HOST, WaitKind};
    use swarm_call::{Call, Step};

    struct Pane {
        host: &'static str,
        open: Call,
        output: u64,
        watcher: Watcher,
    }

    impl Pane {
        fn admitted(host: &'static str) -> Self {
            let mut pane = Self {
                host,
                open: Call::default(),
                output: 0,
                watcher: Watcher::default(),
            };
            pane.open.update(Step::PreToolUse(Some(1)));
            pane.open.update(Step::Admitted(1));
            assert!(!pane.wait(0));
            pane
        }

        fn step(&mut self, next: Option<u64>) {
            if let Some(step) = next {
                self.open.update(Step::PreToolUse(Some(step)));
                self.open.update(Step::Admitted(step));
            } else {
                self.open.update(Step::PreInvocation);
            }
        }

        fn wait(&mut self, now: u64) -> bool {
            self.watcher.waiting(
                self.host,
                self.open.open(),
                Duration::from_secs(now),
                now.saturating_sub(self.output),
            )
        }
    }

    #[test]
    fn early_denial_retires_on_the_next_step_or_flags_after_three_quiet_seconds() {
        for next in [None, Some(2)] {
            let mut pane = Pane::admitted(ANTIGRAVITY_HOST);
            pane.output = 4;
            pane.step(next);
            assert!(!pane.wait(4));
            assert!(!pane.wait(7));

            let mut pane = Pane::admitted(ANTIGRAVITY_HOST);
            pane.output = 4;
            assert!(!pane.wait(6));
            assert!(pane.wait(7));
            pane.step(next);
            assert!(!pane.wait(7));
            assert!(!pane.wait(10));
        }
    }

    #[test]
    fn late_denial_hides_the_label_and_the_next_step_retires_the_call() {
        for next in [None, Some(2)] {
            let mut pane = Pane::admitted(ANTIGRAVITY_HOST);
            assert!(!pane.wait(4));
            assert!(pane.wait(5));
            pane.output = 6;
            assert!(!pane.wait(6));
            pane.step(next);
            assert!(!pane.wait(6));
            assert!(!pane.wait(9));
        }
    }

    #[test]
    fn redraws_restart_only_silence_and_matching_post_retires_the_prompt() {
        let mut pane = Pane::admitted(ANTIGRAVITY_HOST);
        assert!(pane.wait(5));
        pane.output = 6;
        assert!(!pane.wait(6));
        pane.output = 8;
        assert!(!pane.wait(8));
        assert!(!pane.wait(10));
        assert!(pane.wait(11));
        pane.open.update(Step::PostToolUse(1));
        assert!(!pane.wait(11));
        assert!(!pane.wait(14));
    }

    #[test]
    fn subsequent_admission_has_its_own_clock_and_ignores_the_earlier_post() {
        let mut pane = Pane::admitted(ANTIGRAVITY_HOST);
        assert!(pane.wait(5));
        pane.step(Some(2));
        assert!(!pane.wait(6));
        pane.open.update(Step::PostToolUse(1));
        assert!(!pane.wait(10));
        assert!(pane.wait(11));
        pane.open.update(Step::PostToolUse(2));
        pane.step(Some(2));
        assert!(!pane.wait(20));
    }

    #[test]
    fn claude_code_and_codex_only_flag_the_permission_hook() {
        for host in [CLAUDE_CODE_HOST, CODEX_HOST] {
            let mut pane = Pane::admitted(host);
            assert!(!pane.wait(9), "{host}");
            assert_eq!(
                crate::hook::swarm::change("PermissionRequest", Some("Bash")),
                Some(Some(WaitKind::Permission)),
                "{host}"
            );
        }
    }
}
