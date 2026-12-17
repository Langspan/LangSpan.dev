use super::*;
use serde_json::json;

const SECOND: &str = "claude-code.5d0c3a52-0b9e-4f43-9a51-2f3c6c1b7e10";
const OUTSIDER: &str = "claude-code.0c2f9f6e-8a4d-4a43-b7a1-61d3c3c0f001";

const REPO: [(&str, &str); 3] = [
    ("a.txt", "hello\n"),
    ("README.md", "# demo\n"),
    (".gitignore", "notes/\n"),
];

fn three() -> Vec<SwarmReservation> {
    let mut members = roster();
    members.push(SwarmReservation {
        name: "claude-3".into(),
        host: "claude-code".into(),
        session_id: SECOND.into(),
        lead: false,
    });
    members
}

impl Fixture {
    fn hook(&self, swarm: Option<&str>, body: &Value) -> Value {
        self.host_hook("claude-code", swarm, body)
    }

    fn host_hook(&self, host: &str, swarm: Option<&str>, body: &Value) -> Value {
        let mut command = support::hook_command(&self.state(), host, WORKSPACE, &self.root(), &[]);
        support::in_home(&mut command, &self.base.join("home")).env_remove("LANGSPAN_SWARM");
        if let Some(swarm) = swarm {
            command.env("LANGSPAN_SWARM", swarm);
        }
        let output = support::hook_output(&mut command, body);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap_or(Value::Null)
    }

    fn edit(&self, session: &str, swarm: Option<&str>, path: &str, call: &str) -> Value {
        self.hook(
            swarm,
            &json!({"hook_event_name":"PreToolUse","tool_name":"Edit","tool_use_id":call,
                "session_id":session.trim_start_matches("claude-code."),"cwd":self.root(),
                "tool_input":{"file_path":self.root().join(path),"old_string":"hello","new_string":"bye"}}),
        )
    }

    fn join(&self, sessions: &[&str]) {
        for session in sessions {
            self.send_as("session-start", session, Some(SWARM));
        }
        assert_eq!(self.joined(), sessions.len());
    }

    fn admitted(&self, session: &str) -> usize {
        self.events()
            .iter()
            .filter(|e| matches!(e, Event::LeaseGranted { lease } if lease.session_id == session))
            .count()
    }
}

fn printed_commands(reason: &str) -> Vec<Vec<String>> {
    reason
        .split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|quoted| quoted.strip_prefix("langspan "))
        .enumerate()
        .map(|(n, command)| {
            command
                .split_whitespace()
                .map(|word| match word.trim_matches('"') {
                    "TASK" | "TITLE" => "Ship the parser".to_owned(),
                    "ID" => format!("printed-{n}"),
                    word => word.to_owned(),
                })
                .collect()
        })
        .collect()
}

impl Fixture {
    fn run_printed(&self, reason: &str) -> Vec<(Vec<String>, std::process::Output)> {
        let commands = printed_commands(reason);
        assert!(commands.len() >= 2, "{reason}");
        commands
            .into_iter()
            .map(|words| {
                let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
                support::in_home(&mut command, &self.base.join("home"))
                    .env("LANGSPAN_AUTOSTART", "off")
                    .env_remove("LANGSPAN_SWARM")
                    .arg("--state-dir")
                    .arg(self.state())
                    .args(&words);
                let output = command.output().unwrap();
                let stderr = String::from_utf8_lossy(&output.stderr);
                for parse_error in [
                    "unknown or incomplete command",
                    "unknown option",
                    "needs a value",
                    "mutation requires",
                ] {
                    assert!(!stderr.contains(parse_error), "{words:?}: {stderr}");
                }
                (words, output)
            })
            .collect()
    }
}

#[test]
fn every_command_the_swarm_brief_prints_parses() {
    let f = Fixture::new(&FILES);
    for text in [
        langspan::hook::render_swarm_brief(&brief(true), LEAD, WORKSPACE),
        langspan::hook::render_swarm_brief(&brief(false), MEMBER, WORKSPACE),
    ] {
        let commands = printed_commands(&text);
        for name in ["message", "handoff"] {
            assert!(
                commands
                    .iter()
                    .any(|words| words.first().is_some_and(|word| word == name)),
                "missing {name}: {text}"
            );
        }
        f.run_printed(&text);
    }
}

fn refusal(reply: &Value) -> Option<&str> {
    (reply["hookSpecificOutput"]["permissionDecision"] == "deny").then(|| {
        reply["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap()
    })
}

#[test]
fn a_working_lead_and_its_delegate_can_edit_different_tracked_files() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let mut command = support::hook_command(&f.state(), "claude-code", WORKSPACE, &f.root(), &[]);
    support::in_home(&mut command, &f.base.join("home"))
        .env("LANGSPAN_SWARM", SWARM)
        .env("LANGSPAN_SWARM_WORKING_LEAD", SWARM);
    let body = json!({"hook_event_name":"PreToolUse","tool_name":"Edit","tool_use_id":"direct",
        "session_id":LEAD.trim_start_matches("claude-code."),"cwd":f.root(),
        "tool_input":{"file_path":f.root().join("a.txt"),"old_string":"hello","new_string":"bye"}});
    let output = support::hook_output(&mut command, &body);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(f.admitted(LEAD), 1, "{output:?}");
    assert_eq!(
        refusal(&f.edit(MEMBER, Some(SWARM), "README.md", "delegated")),
        None
    );
    assert_eq!(f.admitted(MEMBER), 1);
}

#[test]
fn a_worker_waits_for_its_own_leads_assignment() {
    let f = Fixture::new(&REPO);
    f.start_with(three());
    f.join(&[LEAD, MEMBER, SECOND]);
    for (id, from, to) in [
        ("another-worker", LEAD, SECOND),
        ("from-peer", SECOND, MEMBER),
        ("my-assignment", LEAD, MEMBER),
    ] {
        let outcome = f.call(
            id,
            Command::SendMessage {
                workspace_id: WORKSPACE.into(),
                from: Some(from.into()),
                to: Some(to.into()),
                text: id.into(),
                paths: vec![],
                to_paths: vec![],
                to_symbol: None,
                remote: false,
                sender_source: None,
                now: false,
            },
        );
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    }
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let out = support::in_home(&mut cli, &f.base.join("home"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_SWARM", SWARM)
        .arg("--state-dir")
        .arg(f.state())
        .args(["brief", MEMBER, "--wait", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let wire: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(wire["outcome"]["message"]["text"], "my-assignment");
}

#[test]
fn a_wait_whose_output_is_lost_keeps_the_assignment_held() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let outcome = f.call(
        "lost-part",
        Command::SendMessage {
            workspace_id: WORKSPACE.into(),
            from: Some(LEAD.into()),
            to: Some(MEMBER.into()),
            text: "lost-part".into(),
            paths: vec![],
            to_paths: vec![],
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
    );
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let mut child = support::in_home(&mut cli, &f.base.join("home"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_SWARM", SWARM)
        .arg("--state-dir")
        .arg(f.state())
        .args(["brief", MEMBER, "--wait", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    assert!(!child.wait().unwrap().success());
    let (view, _) = langspan::ipc::client::status_from(&f.state(), &["messages"]).unwrap();
    let held: Vec<_> = view
        .messages()
        .get(WORKSPACE)
        .into_iter()
        .flatten()
        .map(|m| m.text.clone())
        .collect();
    assert_eq!(
        held,
        vec!["lost-part".to_owned()],
        "an unprinted assignment was acked"
    );
}

#[test]
fn a_worker_that_waits_again_gets_its_next_assignment() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let wait = |sent: &str| {
        let outcome = f.call(
            sent,
            Command::SendMessage {
                workspace_id: WORKSPACE.into(),
                from: Some(LEAD.into()),
                to: Some(MEMBER.into()),
                text: sent.into(),
                paths: vec![],
                to_paths: vec![],
                to_symbol: None,
                remote: false,
                sender_source: None,
                now: false,
            },
        );
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let out = support::in_home(&mut cli, &f.base.join("home"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_SWARM", SWARM)
            .arg("--state-dir")
            .arg(f.state())
            .args(["brief", MEMBER, "--wait", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let wire: Value = serde_json::from_slice(&out.stdout).unwrap();
        wire["outcome"]["message"]["text"].clone()
    };
    assert_eq!(wait("first-part"), "first-part");
    let (view, _) = langspan::ipc::client::status_from(&f.state(), &["messages"]).unwrap();
    let held: Vec<_> = view
        .messages()
        .get(WORKSPACE)
        .into_iter()
        .flatten()
        .map(|m| m.text.clone())
        .collect();
    assert_eq!(held, Vec::<String>::new(), "a waited assignment stays held");
    assert_eq!(wait("second-part"), "second-part");
}

#[test]
fn a_worker_waits_for_an_assignment_with_a_longest_legal_message_id() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let sent = "m".repeat(128);
    let outcome = f.call(
        &sent,
        Command::SendMessage {
            workspace_id: WORKSPACE.into(),
            from: Some(LEAD.into()),
            to: Some(MEMBER.into()),
            text: "long-id-assignment".into(),
            paths: vec![],
            to_paths: vec![],
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
    );
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let out = support::in_home(&mut cli, &f.base.join("home"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_SWARM", SWARM)
        .arg("--state-dir")
        .arg(f.state())
        .args(["brief", MEMBER, "--wait", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let wire: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(wire["outcome"]["message"]["text"], "long-id-assignment");
    let (view, _) = langspan::ipc::client::status_from(&f.state(), &["messages"]).unwrap();
    assert!(
        view.messages()
            .get(WORKSPACE)
            .into_iter()
            .flatten()
            .next()
            .is_none(),
        "the waited assignment stays held"
    );
}

#[test]
fn a_leads_edit_of_a_kept_file_is_refused_naming_an_idle_worker_first() {
    let f = Fixture::new(&REPO);
    f.start_with(three());
    f.join(&[LEAD, MEMBER, SECOND]);
    f.send_as("stop", SECOND, Some(SWARM));

    let reply = f.edit(LEAD, Some(SWARM), "a.txt", "lead-edit-1");
    let reason =
        refusal(&reply).unwrap_or_else(|| panic!("the lead's edit was not refused: {reply}"));
    let idle = reason.find(SECOND).unwrap_or_else(|| panic!("{reason}"));
    let busy = reason.find(MEMBER).unwrap_or_else(|| panic!("{reason}"));
    assert!(idle < busy, "the idle worker is not named first: {reason}");
    for part in [
        "claude-3".to_owned(),
        "claude-2".to_owned(),
        "\"a.txt\"".to_owned(),
        format!("langspan message {WORKSPACE} "),
        format!("--to {SECOND} --request-id ID`"),
        format!("langspan task add TITLE --session {LEAD} --request-id ID`"),
    ] {
        assert!(reason.contains(&part), "{part:?} is missing: {reason}");
    }
    let again = f.edit(LEAD, Some(SWARM), "a.txt", "lead-edit-1");
    assert_eq!(
        refusal(&again),
        Some(reason),
        "a retry is refused the same way"
    );
    assert_eq!(f.admitted(LEAD), 0, "the refused edit was admitted");
    assert_eq!(
        fs::read_to_string(f.root().join("a.txt")).unwrap(),
        "hello\n"
    );

    fs::create_dir_all(f.root().join("notes")).unwrap();
    fs::write(f.root().join("notes/plan.md"), "hello\n").unwrap();
    let notes = f.edit(LEAD, Some(SWARM), "notes/plan.md", "lead-notes");
    assert_eq!(
        refusal(&notes),
        None,
        "an ignored file is the lead's own: {notes}"
    );
    for (words, output) in f.run_printed(reason) {
        assert!(output.status.success(), "{words:?}: {output:?}");
    }
}

#[test]
fn a_leads_shell_write_of_a_kept_file_is_refused_too() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let reply = f.hook(
        Some(SWARM),
        &json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"lead-shell",
            "session_id":LEAD.trim_start_matches("claude-code."),"cwd":f.root(),
            "tool_input":{"command":"printf 'bye\\n' > a.txt"}}),
    );
    let reason = refusal(&reply)
        .unwrap_or_else(|| panic!("the lead's shell write was not refused: {reply}"));
    assert!(reason.contains(MEMBER), "{reason}");
}

#[test]
fn a_codex_leads_patch_is_refused() {
    const CODEX_LEAD: &str = "codex.6f1e2d3c-4b5a-4968-8776-655443322110";
    let f = Fixture::new(&REPO);
    let mut members = roster();
    members[0].host = "codex".into();
    members[0].session_id = CODEX_LEAD.into();
    f.start_with(members);
    f.join(&[MEMBER]);
    let reply = f.host_hook(
        "codex",
        Some(SWARM),
        &json!({
            "session_id": CODEX_LEAD.trim_start_matches("codex."), "turn_id": "turn",
            "transcript_path": null, "cwd": f.root(), "hook_event_name": "PreToolUse",
            "model": "example", "permission_mode": "default", "tool_name": "apply_patch",
            "tool_use_id": "codex-lead-patch",
            "tool_input": {"command": "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch"},
        }),
    );
    let reason = refusal(&reply)
        .unwrap_or_else(|| panic!("the Codex lead's patch was not refused: {reply}"));
    assert!(reason.contains(&format!("--to {MEMBER}")), "{reason}");
    assert_eq!(f.admitted(CODEX_LEAD), 0);
}

#[test]
fn a_workers_edit_is_admitted() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let reply = f.edit(MEMBER, Some(SWARM), "a.txt", "worker-edit");
    assert_eq!(refusal(&reply), None, "{reply}");
    assert_eq!(f.admitted(MEMBER), 1);
}

#[test]
fn a_lead_with_no_worker_is_told_to_add_one() {
    let f = Fixture::new(&REPO);
    f.start_with(roster().into_iter().filter(|m| m.lead).collect());
    f.join(&[LEAD]);
    let reply = f.edit(LEAD, Some(SWARM), "a.txt", "alone");
    let reason =
        refusal(&reply).unwrap_or_else(|| panic!("the lead's edit was not refused: {reply}"));
    assert!(
        reason.contains(&format!(
            "langspan swarm add --session {LEAD} --host claude-code"
        )),
        "{reason}"
    );
    assert!(reason.contains("--to SESSION --request-id ID`"), "{reason}");
    f.run_printed(reason);
    assert_eq!(f.admitted(LEAD), 0);
}

#[test]
fn a_path_git_cannot_check_is_kept_and_named_without_sinking_the_others() {
    use std::os::unix::fs::PermissionsExt;
    const CODEX_LEAD: &str = "codex.6f1e2d3c-4b5a-4968-8776-655443322110";
    let f = Fixture::new(&REPO);
    fs::create_dir_all(f.root().join("bad")).unwrap();
    fs::write(f.root().join("bad/.gitignore"), "x\n").unwrap();
    let mut members = roster();
    members[0].host = "codex".into();
    members[0].session_id = CODEX_LEAD.into();
    f.start_with(members);
    f.join(&[MEMBER]);
    fs::set_permissions(
        f.root().join("bad/.gitignore"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let reply = f.host_hook(
        "codex",
        Some(SWARM),
        &json!({
            "session_id": CODEX_LEAD.trim_start_matches("codex."), "turn_id": "turn",
            "transcript_path": null, "cwd": f.root(), "hook_event_name": "PreToolUse",
            "model": "example", "permission_mode": "default", "tool_name": "apply_patch",
            "tool_use_id": "codex-lead-unreadable",
            "tool_input": {"command": "*** Begin Patch\n*** Add File: notes/plan.md\n+a\n*** Add File: bad/c.txt\n+c\n*** End Patch"},
        }),
    );
    fs::set_permissions(
        f.root().join("bad/.gitignore"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let reason = refusal(&reply)
        .unwrap_or_else(|| panic!("the Codex lead's patch was not refused: {reply}"));
    assert!(
        reason.contains("couldn't check whether Git ignores \"bad/c.txt\", so it counts as kept"),
        "{reason}"
    );
    assert!(
        !reason.contains("notes/plan.md"),
        "an ignored file was refused: {reason}"
    );
}

#[test]
fn names_git_would_read_as_pathspecs_or_quote_are_checked_literally() {
    let f = Fixture::new(&REPO);
    fs::create_dir_all(f.root().join("notes")).unwrap();
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let reply = f.hook(
        Some(SWARM),
        &json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"lead-magic",
            "session_id":LEAD.trim_start_matches("claude-code."),"cwd":f.root(),
            "tool_input":{"command":"printf 'a\\n' > notes/plan.md && printf 'b\\n' > ':!b.txt'"}}),
    );
    let reason = refusal(&reply)
        .unwrap_or_else(|| panic!("the lead's shell write was not refused: {reply}"));
    assert!(reason.contains("\":!b.txt\""), "{reason}");
    assert!(
        !reason.contains("couldn't check"),
        "a name with pathspec magic was not checked literally: {reason}"
    );
    assert!(
        !reason.contains("notes/plan.md"),
        "an ignored file was refused: {reason}"
    );

    let quoted = f.hook(
        Some(SWARM),
        &json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"lead-quoted",
            "session_id":LEAD.trim_start_matches("claude-code."),"cwd":f.root(),
            "tool_input":{"command":"printf 'a\\n' > 'notes/say \"hi\".md'"}}),
    );
    assert_eq!(
        refusal(&quoted),
        None,
        "an ignored path Git quotes was refused: {quoted}"
    );
    assert_eq!(f.admitted(LEAD), 1, "{quoted}");
}

#[test]
fn a_kept_file_whose_name_is_pathspec_magic_is_refused() {
    let f = Fixture::new(&REPO);
    fs::write(f.root().join(".gitignore"), "/foo\n").unwrap();
    fs::create_dir_all(f.root().join(":")).unwrap();
    fs::write(f.root().join(":/foo"), "hello\n").unwrap();
    support::git_fixed_date(&f.root(), &["add", "."]);
    support::git_fixed_date(&f.root(), &["commit", "--quiet", "-m", "magic"]);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let reply = f.edit(LEAD, Some(SWARM), ":/foo", "lead-magic-name");
    let reason = refusal(&reply)
        .unwrap_or_else(|| panic!("the lead's edit of a kept file was admitted: {reply}"));
    assert!(reason.contains("\":/foo\""), "{reason}");
    assert_eq!(f.admitted(LEAD), 0);
}

#[test]
fn a_session_outside_the_swarm_is_unaffected() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD, MEMBER]);
    let reply = f.edit(OUTSIDER, None, "a.txt", "outsider-edit");
    assert_eq!(refusal(&reply), None, "{reply}");
    assert_eq!(f.admitted(OUTSIDER), 1);
}

#[test]
fn a_wait_that_races_the_workers_join_waits_for_the_join() {
    let f = Fixture::new(&REPO);
    f.start_swarm();
    f.join(&[LEAD]);
    f.send_as("session-start", MEMBER, None);
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let mut child = support::in_home(&mut cli, &f.base.join("home"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_SWARM", SWARM)
        .arg("--state-dir")
        .arg(f.state())
        .args(["brief", MEMBER, "--wait", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    support::holds_for(
        "brief --wait still waiting before the join",
        std::time::Duration::from_secs(2),
        || child.try_wait().unwrap().is_none(),
    );
    f.send_as("session-start", MEMBER, Some(SWARM));
    assert_eq!(f.joined(), 2);
    let outcome = f.call(
        "after-join",
        Command::SendMessage {
            workspace_id: WORKSPACE.into(),
            from: Some(LEAD.into()),
            to: Some(MEMBER.into()),
            text: "after-join".into(),
            paths: vec![],
            to_paths: vec![],
            to_symbol: None,
            remote: false,
            sender_source: None,
            now: false,
        },
    );
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let wire: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(wire["outcome"]["message"]["text"], "after-join");
}
