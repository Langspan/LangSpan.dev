use super::*;
use langspan_core::{State, apply, decide};
use serde_json::{Value, json};

struct Core(State);

impl Core {
    fn send(&mut self, command: Value, now: u64) -> Outcome {
        let command: Command = serde_json::from_value(command).unwrap();
        let decision = decide(&self.0, &command, "req", now);
        for event in &decision.events {
            apply(&mut self.0, event).unwrap();
        }
        decision.outcome
    }

    fn swarm(count: usize, joined: usize) -> Self {
        let mut core = Self(State::default());
        core.send(
            json!({"op":"workspace_register","workspace_id":"w","root":"/work/w"}),
            0,
        );
        let members: Vec<_> = (1..=count)
            .map(|n| {
                json!({"name":format!("claude-{n}"),"host":"claude-code",
                "session_id":format!("claude-code.agent{n}"),"lead":n==1})
            })
            .collect();
        core.send(
            json!({"op":"swarm_start","swarm_id":"s1","workspace_id":"w","members":members}),
            1,
        );
        for n in 1..=count {
            core.send(
                json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"started",
                "member":format!("claude-{n}"),"pane_id":format!("%{n}"),"pid":n}}),
                2,
            );
            if n <= joined {
                core.send(
                    json!({"op":"session_register","workspace_id":"w",
                    "session_id":format!("claude-code.agent{n}")}),
                    3,
                );
                core.send(
                    json!({"op":"swarm_attach","swarm_id":"s1",
                    "session_id":format!("claude-code.agent{n}")}),
                    4,
                );
            }
        }
        core
    }

    fn wait(&mut self, n: usize, kind: &str, now: u64) {
        self.send(
            json!({"op":"observe_session_waiting",
            "session_id":format!("claude-code.agent{n}"),"waiting":kind}),
            now,
        );
    }

    fn dashboard(&mut self, now: u64) -> Dashboard {
        let Outcome::Dashboard { dashboard } = self.send(json!({"op":"dashboard"}), now) else {
            panic!("expected a dashboard");
        };
        dashboard
    }

    fn shown(&mut self, now: u64) -> (String, String) {
        let dashboard = self.dashboard(now);
        (
            render(&dashboard, Some("s1"), |_| None),
            window_title(&dashboard, "s1"),
        )
    }
}

#[test]
fn a_permission_prompt_outranks_an_idle_worker() {
    let mut core = Core::swarm(3, 3);
    core.wait(2, "idle", 10);
    core.wait(3, "permission", 20);
    let (text, title) = core.shown(30);
    assert!(
        text.contains("⚑ claude-3 is waiting on you: permission prompt"),
        "{text}"
    );
    let at = |name| text.find(name).unwrap();
    assert!(at("claude-1  lead") < at("claude-2  agent"), "{text}");
    assert!(text.contains("◇ idle at its input"), "{text}");
    assert!(text.contains("⚑ waiting: permission prompt"), "{text}");
    assert_eq!(
        title,
        "LangSpan · ⚑ claude-3 waiting: permission prompt · 1 working"
    );
    let dashboard = core.dashboard(31);
    assert_eq!(window_name(&dashboard, "s1"), "LangSpan ⚑ claude-3");
    let pane = waiting(&dashboard.swarms[0]).and_then(|m| m.pane.as_ref());
    assert_eq!(pane.map(|p| p.pane_id.as_str()), Some("%3"));
    core.send(
        json!({"op":"observe_session_waiting","session_id":"claude-code.agent3","waiting":null}),
        40,
    );
    let (_, title) = core.shown(41);
    assert!(
        title.contains("claude-2 waiting: idle at its input"),
        "{title}"
    );
}

#[test]
fn a_member_that_has_not_joined_after_twenty_seconds_is_flagged_with_why() {
    let mut core = Core::swarm(2, 1);
    let (text, _) = core.shown(10_000);
    assert!(!text.contains("No agent is waiting"), "{text}");
    assert!(text.contains("◌ Not joined yet: claude-2."), "{text}");
    assert!(text.contains("◌ starting"), "{text}");
    let (text, title) = core.shown(20_003);
    assert!(
        text.contains(
            "claude-2 hasn't joined; it may be asking you to trust this folder or to sign in."
        ),
        "{text}"
    );
    assert!(text.contains("⚑ hasn't joined"), "{text}");
    assert!(title.contains("claude-2 waiting: not joined"), "{title}");
}

#[test]
fn a_wait_ends_for_each_new_need_and_not_again_for_one_already_told() {
    let mut core = Core::swarm(3, 2);
    let keys = |core: &mut Core, now| -> Vec<String> {
        let dashboard = core.dashboard(now);
        let needs = wait::needs(&dashboard.swarms[0]);
        needs.into_iter().map(|need| need.key).collect()
    };
    assert!(keys(&mut core, 10_000).is_empty());
    let absent = keys(&mut core, 20_003);
    assert!(absent[0].starts_with("claude-3:"), "{absent:?}");
    assert_eq!(
        keys(&mut core, 90_000),
        absent,
        "the same wait keeps its key"
    );
    core.wait(2, "idle", 90_001);
    assert_eq!(keys(&mut core, 90_002), absent, "the lead still works");
    core.wait(2, "permission", 90_003);
    let both = keys(&mut core, 90_004);
    assert_eq!(both.len(), 2, "{both:?}");
    core.send(
        json!({"op":"observe_session_waiting","session_id":"claude-code.agent2","waiting":null}),
        90_005,
    );
    core.wait(2, "permission", 90_006);
    let again = keys(&mut core, 90_007);
    assert_ne!(again, both, "a later prompt is another need");

    let mut core = Core::swarm(2, 2);
    core.wait(1, "idle", 10);
    assert!(keys(&mut core, 11).is_empty(), "an agent still works");
    core.wait(2, "idle", 12);
    let done = keys(&mut core, 13);
    assert_eq!(done.len(), 1, "{done:?}");
    assert!(done[0].starts_with("claude-1:"), "{done:?}");
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stands {
    Starting,
    NotJoined,
    Working,
    Prompt,
    Idle,
    SessionEnded,
    PaneClosed,
}

use Stands::*;
const STANDS: [Stands; 7] = [
    Starting,
    NotJoined,
    Working,
    Prompt,
    Idle,
    SessionEnded,
    PaneClosed,
];
const NOW: u64 = 1_000_000;

/// One member as `stands` since `at`, with the hooks its tool has:
/// Antigravity reports no end of a reply, it only falls silent.
fn placed(snapshot: &mut Value, n: usize, host: &str, stands: Stands, at: u64) {
    let state = &mut snapshot["state"];
    let session = format!("{host}.agent{n}");
    let stamp = |at: u64| json!({"generation": 0, "at_ms": at});
    let member = &mut state["swarms"]["s1"]["members"][n - 1];
    member["host"] = host.into();
    member["session_id"] = session.clone().into();
    let started = if stands == Starting { NOW - 1_000 } else { 100 };
    member["pane"]["started"] = stamp(started);
    let (joined, left, wait) = match stands {
        Starting | NotJoined => ("started", None, None),
        Working => ("joined", None, None),
        Prompt => ("joined", None, Some("permission")),
        Idle => ("joined", None, (host != "antigravity").then_some("idle")),
        SessionEnded => ("exited", Some("session_ended"), None),
        PaneClosed => ("exited", Some("pane_closed"), None),
    };
    member["state"] = joined.into();
    member["exit_reason"] = left.into();
    member["waiting"] = wait.map_or(
        Value::Null,
        |kind| json!({"kind": kind, "since": stamp(at)}),
    );
    let seen = if stands == Working { NOW - 1_000 } else { at };
    let old = format!("claude-code.agent{n}");
    for map in ["sessions", "activity"] {
        let row = state[map][&old].clone();
        state[map][&session] = row;
        state[map][&session]["session_id"] = session.clone().into();
    }
    for seen_at in ["last_ms", "last_hook_ms"] {
        state["activity"][&session][seen_at] = seen.into();
    }
}

fn told(base: &Value, hosts: [&str; 3], stands: [(Stands, u64); 3], now: u64) -> Vec<String> {
    let mut snapshot = base.clone();
    for (i, (stands, at)) in stands.into_iter().enumerate() {
        placed(&mut snapshot, i + 1, hosts[i], stands, at);
    }
    let record: langspan_core::SnapshotRecord = serde_json::from_value(snapshot).unwrap();
    let dashboard = Core(record.into_state()).dashboard(now);
    let needs = wait::needs(&dashboard.swarms[0]);
    needs.into_iter().map(|need| need.key).collect()
}

/// Every state of a lead and two workers, and every step from one to the
/// next: whenever nobody can go on, that step tells the person something
/// new, and nothing is told a second time.
#[test]
fn whenever_nobody_can_go_on_the_person_is_told_once_for_each_new_reason() {
    let mut core = Core::swarm(3, 3);
    for n in 1..=3 {
        core.send(
            json!({"op":"session_seen","session_id":format!("claude-code.agent{n}")}),
            5,
        );
    }
    let base = serde_json::to_value(langspan_core::SnapshotRecord::of(&core.0)).unwrap();
    let mut wrong = std::collections::BTreeSet::new();
    let mut check = |right: bool,
                     why: &str,
                     hosts: [&str; 3],
                     from: &dyn std::fmt::Debug,
                     to: &dyn std::fmt::Debug| {
        if !right {
            wrong.insert(format!("{why}: {hosts:?} {from:?} -> {to:?}"));
        }
    };
    for hosts in [
        ["claude-code", "codex", "antigravity"],
        ["antigravity", "claude-code", "codex"],
        ["codex", "antigravity", "claude-code"],
    ] {
        for from in STANDS
            .iter()
            .flat_map(|a| STANDS.iter().flat_map(move |b| STANDS.map(|c| [*a, *b, c])))
        {
            let mut before = [(from[0], 1_000), (from[1], 1_001), (from[2], 1_002)];
            let known = told(&base, hosts, before, NOW);
            if !from.iter().any(|s| matches!(s, Starting | Working)) {
                let later = told(&base, hosts, before, NOW + 60_000);
                check(later == known, "told twice", hosts, &from, &from);
            }
            let unique: std::collections::BTreeSet<_> = known.iter().collect();
            check(
                unique.len() == known.len(),
                "two reasons share a key",
                hosts,
                &from,
                &from,
            );
            for (i, to) in (0..3).flat_map(|i| STANDS.map(|to| (i, to))) {
                if from[i] == to
                    || to == Starting
                    || from.iter().all(|s| matches!(s, SessionEnded | PaneClosed))
                {
                    continue;
                }
                let was = std::mem::replace(&mut before[i], (to, 5_000));
                let now = before.map(|(stands, _)| stands);
                let new: Vec<_> = told(&base, hosts, before, NOW)
                    .into_iter()
                    .filter(|key| !known.contains(key))
                    .collect();
                before[i] = was;
                let stuck = !now.iter().any(|s| matches!(s, Starting | Working));
                let left = |s| matches!(s, SessionEnded | PaneClosed);
                let own = matches!(to, NotJoined | Prompt) || (left(to) && !left(from[i]));
                check(
                    !stuck || !new.is_empty() || (left(to) && left(from[i])),
                    "nobody told",
                    hosts,
                    &from,
                    &now,
                );
                check(
                    !own || new
                        .iter()
                        .any(|key| key.starts_with(&format!("claude-{}:", i + 1))),
                    "its own wait untold",
                    hosts,
                    &from,
                    &now,
                );
            }
        }
    }
    let shown: Vec<_> = wrong.iter().take(12).collect();
    assert!(wrong.is_empty(), "{} of them: {shown:#?}", wrong.len());
}

#[test]
fn antigravity_names_its_hook_list_its_last_activity_and_an_inferred_wait() {
    let mut core = Core::swarm(2, 1);
    let mut snapshot = serde_json::to_value(langspan_core::SnapshotRecord::of(&core.0)).unwrap();
    let agy = &mut snapshot["state"]["swarms"]["s1"]["members"][1];
    agy["name"] = "agy-2".into();
    agy["host"] = "antigravity".into();
    agy["session_id"] = "antigravity.reserved".into();
    core.0 = serde_json::from_value::<langspan_core::SnapshotRecord>(snapshot)
        .unwrap()
        .into_state();
    let (text, _) = core.shown(22_000);
    assert!(text.contains("agy-2 hasn't joined. Its project hooks may not be loaded. Check /hooks for the langspan-project group."), "{text}");
    let session = "antigravity.agent";
    core.send(
        json!({"op":"session_register","workspace_id":"w","session_id":session}),
        22_001,
    );
    core.send(
        json!({"op":"swarm_attach","swarm_id":"s1","member":"agy-2","pane_id":"%2",
        "session_id":session, "join_event":"SessionStart"}),
        22_002,
    );
    core.send(json!({"op":"session_seen","session_id":session}), 23_000);
    core.send(
        json!({"op":"observe_session_waiting","session_id":session,"waiting":"idle"}),
        24_000,
    );
    let (text, title) = core.shown(28_000);
    assert!(text.contains("last activity 5s ago"), "{text}");
    assert_eq!(title, "LangSpan · 2 working");
    core.send(
        json!({"op":"observe_session_waiting","session_id":session,
        "waiting":"permission","wait_source":"inferred"}),
        29_000,
    );
    let (text, _) = core.shown(30_000);
    assert!(
        text.contains("agy-2 may be asking you (inferred)"),
        "{text}"
    );
}

#[test]
fn an_ended_run_keeps_its_reason_summary_and_members() {
    let mut core = Core::swarm(2, 2);
    core.send(
        json!({"op":"swarm_end","swarm_id":"s1","by":"claude-code.agent1","confirmed":false,
        "summary":"Review the parser"}),
        5,
    );
    let mut dashboard = core.dashboard(6);
    dashboard.swarms[0].notice_count = 2;
    let text = render(&dashboard, None, |_| panic!("an ended run has no progress"));
    for fact in [
        "Run ended: lead_ended",
        "Lead summary: Review the parser",
        "claude-1  lead   ◇ open for review · 2 notices waiting",
        "claude-2  agent  ◇ open for review",
    ] {
        assert!(text.contains(fact), "{text}");
    }
    assert_eq!(window_title(&dashboard, "s1"), "LangSpan · 0 working");
}

#[test]
fn text_from_agents_cannot_control_the_terminal() {
    let mut core = Core::swarm(1, 1);
    let mut dashboard = core.dashboard(5);
    dashboard.swarms[0].swarm.members[0].reservation.name = "a\x1b[2Jb\n".into();
    for agent in &mut dashboard.agents {
        agent.task = Some("x\x1b]0;owned\x07\ny".into());
    }
    let text = render(&dashboard, None, |_| None);
    assert!(
        !text.contains(|c: char| c.is_control() && c != '\n'),
        "{text:?}"
    );
    assert_eq!(text.lines().count(), 4, "{text}");
    assert!(!window_title(&dashboard, "s1").contains('\x1b'));
}

#[test]
fn progress_counts_each_state_in_words() {
    let said = progress(Some(Tasks {
        total: 5,
        done: 2,
        verified: 1,
        claimed: 1,
        blocked: 0,
    }));
    assert_eq!(said, "Tasks · 2 of 5 done · 1 verified · 1 claimed");
    assert!(progress(None).contains("not read yet"));
    assert!(progress(Some(Tasks::default())).contains("none yet"));
}

#[test]
fn no_swarm_says_how_to_start_one() {
    let mut core = Core(State::default());
    let mut dashboard = core.dashboard(1);
    dashboard.more_swarms = 3;
    let text = render(&dashboard, None, |_| None);
    assert!(text.contains("langspan swarm start"), "{text}");
    assert!(text.contains("3 more swarms are running"), "{text}");
}

#[test]
fn every_kind_of_hold_is_named_for_this_workspace_only() {
    let mut core = Core::swarm(2, 2);
    core.send(
        json!({"op":"workspace_register","workspace_id":"v","root":"/work/v"}),
        5,
    );
    core.send(
        json!({"op":"session_register","workspace_id":"v","session_id":"codex.far"}),
        5,
    );
    let mut dashboard = core.dashboard(6);
    let collision = |kind: &str, workspace: &str, session: &str| {
        json!({"id":kind,"kind":kind,"workspace_id":workspace,"paths":["a.rs"],
            "sessions":[session],"at_ms":1,"state":"open"})
    };
    let (one, two) = ("claude-code.agent1", "claude-code.agent2");
    dashboard.collisions.items = serde_json::from_value(json!([
        collision("stale", "w", one),
        collision("unread_lines", "w", two),
        collision("commit", "w", one),
        collision("landing", "w", two),
        collision("commit", "v", "codex.far"),
    ]))
    .unwrap();
    let row = |session: &str, path: &str| json!({"session_id":session,"paths":[path],"more_paths":0,"holders":[two],"age_ms":null});
    dashboard.denials = serde_json::from_value(json!({
        "conflicts":[row(one, "b.rs"), row("codex.far", "far.rs")],
        "more_conflicts":false,
        "stale_refusals":[row(one, "a.rs"), row(two, "c.rs")],
        "more_stale_refusals":false,
        "window":10
    }))
    .unwrap();
    dashboard.push_turns = serde_json::from_value(json!([{
        "workspace_id":"w","onto":"main","holder_session":one,"held_ms":1,
        "waiting":[{"ticket":"t","session_id":two,"position":1,"waited_ms":1,"wait_left_ms":1}],"more_waiting":0
    }]))
    .unwrap();
    let all = [
        format!("{one} refused b.rs: {two} was editing it"),
        format!("{one} must reread a.rs: it changed since its last read"),
        format!("{two} must reread a.rs: it contains changed lines"),
        format!("{two} had to reread c.rs: it had changed"),
        format!("{one}'s commit is held: it would take another agent's changes to a.rs"),
        format!("{two}'s landing is held: changes to a.rs could not be combined"),
        format!(
            "{two} is waiting for its turn to land on main: number 1 in line, {one} is landing now"
        ),
    ];
    assert_eq!(held(&dashboard, Some("w"), None), all);
    let own: Vec<_> = all
        .iter()
        .filter(|line| line.starts_with(two))
        .cloned()
        .collect();
    assert_eq!(held(&dashboard, Some("w"), Some(two)), own);
    let everywhere = held(&dashboard, None, None).join("\n");
    assert!(
        everywhere.contains("codex.far refused far.rs"),
        "{everywhere}"
    );
    let text = render(&dashboard, Some("s1"), |_| None);
    assert!(all.iter().all(|line| text.contains(line)), "{text}");
    assert!(!text.contains("far"), "{text}");
}

#[test]
fn a_name_reaches_a_member_or_a_session_of_the_same_workspace() {
    let mut core = Core::swarm(2, 2);
    for (workspace, session) in [("w", "codex.near"), ("v", "codex.far")] {
        core.send(
            json!({"op":"workspace_register","workspace_id":workspace,"root":format!("/work/{workspace}")}),
            5,
        );
        core.send(
            json!({"op":"session_register","workspace_id":workspace,"session_id":session}),
            6,
        );
    }
    let dashboard = core.dashboard(7);
    let view = swarm(&dashboard, "w", None).unwrap();
    let pane = |name| named(&dashboard, view, name).map(|who| (who.session_id, who.pane_id));
    let second = ("claude-code.agent2".to_owned(), Some("%2".to_owned()));
    assert_eq!(pane("claude-2").unwrap(), second);
    assert_eq!(pane("claude-code.agent2").unwrap(), second);
    assert_eq!(pane("codex.near").unwrap(), ("codex.near".to_owned(), None));
    let lost = pane("codex.far").unwrap_err().to_string();
    assert!(lost.contains("claude-1, claude-2"), "{lost}");
    assert!(swarm(&dashboard, "v", None).is_err());
}

#[test]
fn a_members_pane_does_not_run_the_swarms_window() {
    let pane = |member: Option<&'static str>| {
        controls("s1", |name| match name {
            "LANGSPAN_SWARM" => Some("s1".into()),
            _ => member.map(str::to_owned),
        })
    };
    assert!(pane(None));
    assert!(!pane(Some("codex-2")));
    assert!(!controls("s1", |_| None));
}
