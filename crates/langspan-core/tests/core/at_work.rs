use crate::records::{self, SessionPrompt, SessionRegister};
use langspan_core::{
    ClockAnchor, Command, Event, State, StatusSummary, apply, shrink_status, status_view,
};

const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
const WALL: u64 = 1_800_000_000_000;

fn run(state: &mut State, id: &str, command: Command, now: u64) {
    records::run_ok(state, id, command, now);
}

fn start(state: &mut State, generation: u64, clock_ms: u64, wall_ms: u64) {
    apply(state, &Event::Booted { generation }).unwrap();
    let anchor = ClockAnchor {
        generation,
        clock_ms,
        wall_ms,
    };
    apply(state, &Event::ClockAnchored { anchor }).unwrap();
}

fn works(state: &mut State, session: &str, parent: Option<&str>, task: &str, now: u64) {
    let register = SessionRegister {
        parent: parent.map(str::to_owned),
        ..SessionRegister::default()
    };
    run(
        state,
        &format!("s-{session}-{now}"),
        register.of(session, "shop"),
        now,
    );
    let prompt = SessionPrompt::default().of(session, task);
    run(state, &format!("p-{session}-{now}"), prompt, now);
}

fn ends(state: &mut State, session: &str, now: u64) {
    let session_id = session.to_owned();
    run(
        state,
        &format!("e-{session}"),
        Command::SessionEnd { session_id },
        now,
    );
}

fn restarted_with_50_old_sessions() -> (State, u64) {
    let mut state = State::default();
    let long_up = 15 * DAY;
    start(&mut state, 1, long_up, WALL);
    run(
        &mut state,
        "w",
        records::workspace("shop", "/work/shop"),
        long_up,
    );
    let git = Command::ObserveWorkspaceGit {
        workspace_id: "shop".into(),
        repository_id: "repo".into(),
        branch_ref: Some("refs/heads/main".into()),
    };
    run(&mut state, "g", git, long_up);
    for n in 0..50 {
        let (id, at) = (format!("claude-code.old-{n:02}"), long_up + n * MINUTE);
        works(&mut state, &id, None, "An old task", at);
        ends(&mut state, &id, at + 1);
    }
    start(&mut state, 2, MINUTE, WALL + 3 * DAY);
    let now = 10 * MINUTE;
    works(
        &mut state,
        "codex.one",
        None,
        "Rename fetch_user to load_user",
        now - 5 * MINUTE,
    );
    works(
        &mut state,
        "claude-code.two",
        None,
        "Add a page",
        now - MINUTE,
    );
    (state, now)
}

fn ids(summary: &StatusSummary) -> Vec<&str> {
    summary
        .at_work
        .as_ref()
        .unwrap()
        .0
        .iter()
        .map(|(id, ..)| id.as_str())
        .collect()
}

fn cut_to(state: &State, now: u64, bytes: usize) -> (State, StatusSummary) {
    let (mut view, mut summary) = status_view(state, now);
    shrink_status(&mut view, &mut summary, |state, summary| {
        serde_json::to_vec(&(state, summary)).unwrap().len() <= bytes
    });
    (view, summary)
}

#[test]
fn a_live_child_after_restart_cannot_put_an_ended_parent_back_at_work() {
    let (mut state, now) = restarted_with_50_old_sessions();
    works(
        &mut state,
        "codex.child",
        Some("claude-code.old-00"),
        "Check the page",
        now,
    );
    let (_, summary) = cut_to(&state, now, 6_000);
    let rows = ids(&summary);
    assert_eq!(rows, ["codex.child", "claude-code.two", "codex.one"]);
    assert_eq!(
        summary.at_work.as_ref().unwrap().0[0].3.as_deref(),
        Some("Check the page")
    );
    assert!(matches!(summary.at_work, Some((_, 0, 0))));

    let copy = "claude-code.old-01.wa1b2c3d4";
    works(&mut state, copy, None, "Check another folder", now + 1);
    let (_, summary) = cut_to(&state, now + 1, 6_000);
    assert_eq!(
        ids(&summary),
        [copy, "codex.child", "claude-code.two", "codex.one"]
    );
}

#[test]
fn the_overview_excludes_pre_restart_sessions_that_status_still_shows() {
    let (state, now) = restarted_with_50_old_sessions();
    let (view, summary) = status_view(&state, now);

    assert_eq!(view.sessions(), state.sessions());
    assert_eq!(summary.omitted_sessions, 0);
    let shown = ids(&summary);
    assert_eq!(shown, ["claude-code.two", "codex.one"]);
    assert_eq!(view.sessions().len() - shown.len(), 50);
    assert!(matches!(summary.at_work, Some((_, 0, 0))));
}

#[test]
fn live_rows_survive_when_ended_sessions_fill_the_status_reply() {
    let (mut state, now) = restarted_with_50_old_sessions();
    for n in 0..50 {
        let id = format!("claude-code.short-{n:02}");
        works(&mut state, &id, None, "A short task", now + n);
        ends(&mut state, &id, now + n);
    }
    let now = now + MINUTE;
    assert_eq!(status_view(&state, now).0.sessions().len(), 102);
    let (view, summary) = cut_to(&state, now, 6_000);
    assert!(view.sessions().len() < 52);
    assert!(!view.sessions().contains_key("codex.one"));
    let shown = ids(&summary);
    assert_eq!(shown, ["claude-code.two", "codex.one"]);
    assert!(matches!(summary.at_work, Some((_, 0, 0))));
}

#[test]
fn who_is_at_work_is_named_with_folder_branch_and_task_the_newest_first() {
    let (state, now) = restarted_with_50_old_sessions();
    let (_, summary) = cut_to(&state, now, 6_000);
    let at_work: Vec<_> = (summary.at_work.as_ref().unwrap().0.iter())
        .map(|(id, _, _, task, age, _)| {
            (
                id.as_str(),
                task.as_deref().unwrap_or_default(),
                age / MINUTE,
            )
        })
        .collect();
    assert_eq!(
        at_work,
        [
            ("claude-code.two", "Add a page", 1),
            ("codex.one", "Rename fetch_user to load_user", 5),
        ]
    );
    for (_, root, branch, ..) in &summary.at_work.as_ref().unwrap().0 {
        assert_eq!(root, "shop");
        assert_eq!(branch.as_deref(), Some("refs/heads/main"));
    }
    assert!(matches!(summary.at_work, Some((_, 0, 0))));
}

#[test]
fn one_line_stands_for_a_session_its_subagents_and_its_folders() {
    let (mut state, now) = restarted_with_50_old_sessions();
    let main = "claude-code.two";
    for (id, at) in [("claude-code.two.a1", now), ("claude-code.two.a2", now)] {
        works(&mut state, id, Some(main), "A part", at);
    }
    let folder = records::workspace("copy", "/copies/shop-1");
    run(&mut state, "copy", folder, now);
    let second = "claude-code.two.wa1b2c3d4";
    let register = SessionRegister::default().of(second, "copy");
    run(&mut state, "second", register, now);
    let seen = Command::SessionSeen {
        session_id: second.into(),
    };
    run(&mut state, "seen", seen, now);
    works(&mut state, "codex.gone", None, "Done", now);
    ends(&mut state, "codex.gone", now);
    let (_, summary) = status_view(&state, now);
    assert_eq!(ids(&summary), [main, "codex.one"]);
    let (_, root, _, task, _, subagents) = &summary.at_work.as_ref().unwrap().0[0];
    assert_eq!(*subagents, 2);
    assert_eq!(root, "shop-1");
    assert_eq!(task.as_deref(), Some("Add a page"));

    for id in ["claude-code.two.a1", "claude-code.two.a2"] {
        ends(&mut state, id, now);
    }
    let later = now + 40 * MINUTE;
    let seen = Command::SessionSeen {
        session_id: "codex.one".into(),
    };
    let stop = records::SessionStop::default().of(main);
    run(&mut state, "stop", stop, now);
    run(&mut state, "seen-later", seen, later);
    let (_, summary) = status_view(&state, later);
    assert_eq!(ids(&summary), ["codex.one"]);
    assert!(matches!(summary.at_work, Some((_, 0, 1))));
}
