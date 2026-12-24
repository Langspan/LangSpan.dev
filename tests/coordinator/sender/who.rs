//! Who speaks, for every way in: an agent as its own session or not at all,
//! the owner only from a terminal of their own, and anyone else as unknown.

use super::*;
use std::io::Read;

const STEP: &str = "with your session ID";

fn shell_call(fixture: &str, with: &[&str]) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let text = fs::read_to_string(path.join(fixture)).unwrap();
    text.lines()
        .rfind(|line| with.iter().all(|part| line.contains(part)))
        .map(|line| serde_json::from_str(line).unwrap())
        .unwrap_or_else(|| panic!("{fixture} has a shell call with {with:?}"))
}

impl Fixture {
    fn recorded(&self, mut event: Value, command: &str) -> Value {
        for (at, value) in [
            ("/cwd", json!(self.work())),
            ("/workspaceRoot", json!(self.work())),
            ("/workspacePaths", json!([self.work()])),
            ("/tool_input/command", json!(command)),
            ("/toolInput/command", json!(command)),
            ("/toolCall/args/CommandLine", json!(command)),
        ] {
            if let Some(old) = event.pointer_mut(at) {
                *old = value;
            }
        }
        event
    }

    fn attach(&self, session: &str, pid: u32) {
        let done = self.terminal(&format!(
            "session attach-pid {session} {pid} --request-id pid-{pid}"
        ));
        assert!(done.status.success(), "{done:?}");
    }

    fn agent(&self, name: &str) -> String {
        let session = format!("claude-code.{name}");
        let start = format!("session start {session} work --request-id s-{name}");
        assert!(self.terminal(&start).status.success(), "{start}");
        session
    }

    fn below_without_a_hook(&self, session: &str, command: &str) -> Output {
        let mut host = support::Owned::spawn(
            support::no_real_host(&mut Process::new("/bin/sh"))
                .args([
                    "-c",
                    "echo ready; read -r go; /bin/sh -c \"$1\"; exit $?",
                    "host",
                ])
                .arg(command)
                .current_dir(self.work())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        );
        let mut stdout = BufReader::new(host.child().stdout.take().unwrap());
        stdout.read_line(&mut String::new()).unwrap();
        self.attach(session, host.id());
        let mut stdin = host.child().stdin.take().unwrap();
        stdin.write_all(b"go\n").unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        stdout.read_to_end(&mut out).unwrap();
        let mut stderr = host.child().stderr.take().unwrap();
        stderr.read_to_end(&mut err).unwrap();
        let status = host.child().wait().unwrap();
        Output {
            status,
            stdout: out,
            stderr: err,
        }
    }

    fn running(&self, session: &str, command: &str) -> support::Owned {
        let event = json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Bash", "tool_use_id": "open", "tool_input": {"command": command},
        });
        let file = self.base.join("event.json");
        fs::write(&file, event.to_string()).unwrap();
        let hook = format!(
            "'{}' hook claude-code --state-dir '{}' --workspace work --root '{}' --budget-ms 4000 < '{}' > /dev/null; exit $?",
            env!("CARGO_BIN_EXE_langspan"),
            self.state().display(),
            self.work().display(),
            file.display()
        );
        let mut host = support::Owned::spawn(
            support::no_real_host(&mut Process::new("/bin/sh"))
                .args([
                    "-c",
                    "/bin/sh -c \"$1\" && echo ready; read -r end",
                    "host",
                    &hook,
                ])
                .current_dir(self.work())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped()),
        );
        let mut ready = String::new();
        let stdout = host.child().stdout.take().unwrap();
        BufReader::new(stdout).read_line(&mut ready).unwrap();
        assert_eq!(ready, "ready\n");
        host
    }

    pub(super) fn person(&self, args: &str) -> (bool, String) {
        self.person_with("NOTHING_OF_AN_AGENT", args)
    }

    fn person_with(&self, marker: &str, args: &str) -> (bool, String) {
        let mut shell = Process::new("/bin/sh");
        shell.args(["-c", &format!("{marker}=1 {}", self.command(args))]);
        let output = support::terminal::person(shell.current_dir(self.work()));
        let said = [output.stdout, output.stderr].concat();
        (
            output.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }
}

#[test]
fn an_agent_in_each_tool_and_its_subagents_are_named_without_naming_themselves() {
    let f = Fixture::new();
    let flat = |path: &str| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        serde_json::from_slice::<Value>(&fs::read(root.join(path)).unwrap()).unwrap()
    };
    let mut claude = flat("claude-code-2.1.336-swarm/permission-request-bash.json");
    claude["hook_event_name"] = json!("PreToolUse");
    claude["tool_use_id"] = json!("toolu_1");
    let mut claude_helper = claude.clone();
    claude_helper["agent_id"] = json!("a1b2c3");
    let codex = "\"tool_name\":\"Bash\"";
    let pre = "\"hook_event_name\":\"PreToolUse\"";
    let mut grok_helper = shell_call("grok-build-1.0.116.jsonl", &[pre, "run_terminal_command"]);
    for key in ["session_id", "sessionId"] {
        grok_helper[key] = json!("00000000-0000-7000-8000-00000000000b");
    }
    grok_helper["agent_type"] = json!("general-purpose");
    let mut agy_helper = flat("antigravity-1.5.14/pre-run-command.json");
    agy_helper["rootConversationId"] = agy_helper["conversationId"].clone();
    agy_helper["conversationId"] = json!("00000000-0000-4000-8000-0000000000b1");
    for (n, (host, event, session)) in [
        (
            "claude-code",
            claude,
            "claude-code.887e9cf6-339b-444f-8672-95a59a9501fa",
        ),
        (
            "claude-code",
            claude_helper,
            "claude-code.887e9cf6-339b-444f-8672-95a59a9501fa.a1b2c3",
        ),
        (
            "codex",
            shell_call("codex-2026-11-26/events.jsonl", &[pre, codex]),
            "codex.00000000-0000-7000-8000-00000000000b",
        ),
        (
            "codex",
            shell_call("codex-0.174.0-subagents.jsonl", &[pre, codex, "agent_id"]),
            "codex.00000000-0000-7000-8000-00000000000a.00000000-0000-7000-8000-00000000000c",
        ),
        (
            "claude-code --caller grok",
            shell_call("grok-build-1.0.116.jsonl", &[pre, "run_terminal_command"]),
            "claude-code.00000000-0000-7000-8000-00000000000a",
        ),
        (
            "claude-code --caller grok",
            grok_helper,
            "claude-code.00000000-0000-7000-8000-00000000000b",
        ),
        (
            "antigravity --event PreToolUse",
            flat("antigravity-1.5.14/pre-run-command.json"),
            "antigravity.00000000-0000-4000-8000-0000000000a1",
        ),
        (
            "antigravity --event PreToolUse",
            agy_helper,
            "antigravity.00000000-0000-4000-8000-0000000000b1",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let send = f.command(&format!("message work 'hi {n}' --request-id m-{n} --json"));
        let both = format!(
            "{send} && {}",
            f.command(&format!("messages retract work last --request-id r-{n}"))
        );
        f.host_event_of(host, f.recorded(event, &both));
        let message = sent(&f.shell(&send));
        let from = message["from"].as_str().unwrap();
        let without_its_workspace = from.split(".w").next().unwrap();
        assert_eq!(without_its_workspace, session, "{host} {n}");
        assert_eq!(message["sender_source"], "shell_hook", "{host} {n}");
        let withdrawn = f.shell(&f.command(&format!(
            "messages retract work last --request-id r-{n} --json"
        )));
        assert!(withdrawn.status.success(), "{session}: {withdrawn:?}");
        let ended = f.state().join("shell");
        fs::remove_dir_all(ended).unwrap();
    }
}

#[test]
fn an_agent_in_a_script_is_refused_until_it_names_its_own_session() {
    let f = Fixture::new();
    f.attach(&id(BOB), f.child.id());
    let head = String::from_utf8(f.shell("git rev-parse HEAD").stdout).unwrap();
    let end = format!("session end {} --request-id e", id(BOB));
    let land = format!("land {}", head.trim());
    for (n, (words, flag)) in [
        ("message work 'x' --request-id m", "--from"),
        ("messages retract work last --request-id r", "--from"),
        ("remember work 'x' --request-id n", "--session"),
        (
            "decide work 'x' a.txt --keep alpha --request-id d",
            "--session",
        ),
        ("collision resolve work c-1 --request-id c", "--session"),
        (&end, "--session"),
        (&land, "--session"),
    ]
    .into_iter()
    .enumerate()
    {
        let script = f.work().join("notify.sh");
        fs::write(&script, format!("{}\n", f.command(words))).unwrap();
        for (way, run) in ["sh notify.sh", "env -i sh notify.sh"]
            .into_iter()
            .enumerate()
        {
            let mine = f.agent(&format!("script-{n}-{way}"));
            let error = refused(&f.below_without_a_hook(&mine, run));
            assert!(
                error.contains(STEP) && error.contains(flag) && error.contains(&mine),
                "{words} by {run}: {error}"
            );
        }
        let another = format!("{} {flag} {}", f.command(words), id(BOB));
        let error = refused(&f.below_without_a_hook(&f.agent(&format!("claims-{n}")), &another));
        assert!(
            error.contains("sender_differs") && error.contains(&id(BOB)),
            "{another}: {error}"
        );
    }
    for (n, words) in [
        "task add x --request-id t --session",
        "swarm join --request-id j --session",
        "swarm start --headless --request-id h --lead",
        "intent end --request-id i",
    ]
    .into_iter()
    .enumerate()
    {
        let another = f.command(&format!("{words} {}", id(BOB)));
        let error = refused(&f.below_without_a_hook(&f.agent(&format!("acts-{n}")), &another));
        assert!(error.contains("sender_differs"), "{another}: {error}");
    }
    assert_eq!(f.sent_messages(), 0);
    let mine = f.agent("named");
    let own = format!("message work 'x' --from {mine} --request-id own --json");
    let own = sent(&f.below_without_a_hook(&mine, &f.command(&own)));
    assert_eq!(own["from"], mine);
}

#[test]
fn only_a_person_in_a_terminal_is_the_owner_also_beside_running_agents() {
    let f = Fixture::new();
    f.attach(&id(ALICE), f.child.id());
    let committing = f.command("commit --mine -m 'hers'");
    let _hers = f.running(ALICE, &committing);
    let decide = "decide work 'keep it' a.txt --keep alpha --request-id";
    for args in [
        "message work 'by hand' --request-id m-1",
        &format!("{decide} d-1"),
        "messages retract work m-1 --request-id r-1",
        "message work 'by hand again' --request-id m-2",
    ] {
        let (done, said) = f.person(args);
        assert!(done, "{args}: {said}");
    }
    let (_, listed) = f.person("decisions work");
    assert!(listed.contains("recorded without a session"), "{listed}");
    let line = f.briefing(BOB);
    assert!(
        line.contains("From the owner to every session: \"by hand again\""),
        "{line}"
    );
    fs::write(f.work().join("a.txt"), "beta\n").unwrap();
    let (done, said) = f.person("commit --mine -m 'not hers'");
    assert!(
        !done && said.contains("no session is running this command"),
        "{said}"
    );

    let sent = sent(&f.terminal("message work 'from cron' --request-id m-3 --json"));
    assert!(
        sent["from"].is_null() && sent["sender_source"].is_null(),
        "{sent}"
    );
    let line = f.briefing(BOB);
    assert!(
        line.contains("From unknown sender to every session: \"from cron\""),
        "{line}"
    );
    let shown = f.terminal("messages show work m-3");
    let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
    assert!(shown.contains("from unknown sender"), "{shown}");
    for args in [
        &format!("{decide} d-2"),
        "messages retract work m-2 --request-id r-2",
    ] {
        let refused = f.terminal(args);
        let said =
            String::from_utf8_lossy(&refused.stdout) + String::from_utf8_lossy(&refused.stderr);
        assert!(
            !refused.status.success() && said.contains("sender_unknown"),
            "{args}: {said}"
        );
    }
    let forged = json!({"version": 10, "request_id": "m-4", "command": {
        "op": "send_message", "workspace_id": "work", "from": null, "to": null,
        "text": "forged", "paths": [], "sender_source": "terminal",
    }});
    let forged = f.shell(&f.command(&format!("request '{forged}' --json")));
    assert!(
        super::sent(&forged)["sender_source"].is_null(),
        "{forged:?}"
    );
}

#[test]
fn an_mcp_call_cannot_claim_another_live_session() {
    let f = Fixture::new();
    f.attach(&id(BOB), f.child.id());
    let call = |n: u32, tool: &str, session: &str, mut arguments: Value| {
        arguments["session_id"] = json!(session);
        json!({"jsonrpc": "2.0", "id": n, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}})
    };
    let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}}});
    let message = json!({"request_id": "m", "workspace_id": "work", "text": "x", "paths": []});
    let commit = json!({"request_id": "c", "workspace_id": "work", "message": "x", "paths": []});
    let script = [
        hello,
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        call(1, "langspan_send_message", &id(BOB), message.clone()),
        call(2, "langspan_commit_mine", &id(BOB), commit),
        call(3, "langspan_send_message", &id(ALICE), message),
    ];
    let lines = script.map(|line| line.to_string()).join("\n");
    let calls = f.work().join("calls.jsonl");
    fs::write(&calls, format!("{lines}\n")).unwrap();
    let serve = format!(
        "(cat calls.jsonl; n=0; while [ $n -lt 300 ] && ! grep -qs '\"id\":3' said; do n=$((n+1)); sleep 0.1; done) | {} | tee said",
        f.command("mcp")
    );
    let output = f.below_without_a_hook(&id(ALICE), &serve);
    let answers: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let answer = |n: u32| {
        let found = answers.iter().find(|answer| answer["id"] == n);
        found
            .unwrap_or_else(|| panic!("no answer {n}: {output:?}"))
            .to_string()
    };
    for n in [1, 2] {
        assert!(answer(n).contains("sender_differs"), "{}", answer(n));
    }
    assert!(answer(3).contains("message_sent"), "{}", answer(3));
    assert_eq!(f.sent_messages(), 1);
}

#[test]
fn what_an_agent_leaves_in_the_environment_is_never_the_owner() {
    let f = Fixture::new();
    for (n, marker) in support::WHAT_AN_AGENT_SETS.into_iter().enumerate() {
        let (sent, said) = f.person_with(marker, &format!("message work 'job' --request-id m-{n}"));
        assert_eq!(sent, marker != "LANGSPAN_SWARM_MEMBER", "{marker}: {said}");
        assert!(!said.contains("this swarm member"), "{marker}: {said}");
        let line = f.briefing(BOB);
        assert!(!line.contains("From the owner"), "{marker}: {line}");
        let decide = format!("decide work 'x' a.txt --keep alpha --request-id d-{n}");
        let (done, said) = f.person_with(marker, &decide);
        assert!(!done && said.contains("terminal of"), "{marker}: {said}");
        for swarm in ["swarm end --yes", "swarm attach --member claude-1"] {
            let (done, said) = f.person_with(marker, swarm);
            assert!(
                !done && said.contains("Only the owner can"),
                "{marker} {swarm}: {said}"
            );
        }
    }
}

#[test]
fn raw_requests_and_releases_pass_the_same_gate() {
    let f = Fixture::new();
    f.attach(&id(BOB), f.child.id());
    let end = json!({"version": 10, "request_id": "e", "command": {
        "op": "swarm_end", "swarm_id": "s", "by": null, "confirmed": true}});
    let end = f.command(&format!("request '{end}'"));
    let error = refused(&f.below_without_a_hook(&f.agent("ends"), &end));
    assert!(error.contains("Only the owner can end"), "{error}");
    let held = f.terminal(&format!("admit {} a.txt --request-id a", id(BOB)));
    assert!(held.status.success(), "{held:?}");
    let release = f.command(&format!("release a.txt --session {}", id(BOB)));
    let error = refused(&f.below_without_a_hook(&f.agent("releases"), &release));
    assert!(error.contains("sender_differs"), "{error}");
}

#[test]
fn a_named_session_is_taken_where_the_callers_above_cannot_be_read() {
    let f = Fixture::new();
    let _his = f.running(BOB, &f.command("message work 'his'"));
    let mine = format!("message work 'mine' --from {} --json", id(ALICE));
    let said = f.work().join("said.json");
    let detached = format!(
        "(while [ \"$(ps -o ppid= -p $$)\" ] ; do sleep 0.05; done; exec {} --request-id d) > '{}' 2>&1 &",
        f.command(&mine),
        said.display()
    );
    assert!(f.shell(&detached).status.success());
    support::wait_until("the detached answer", Duration::from_secs(20), || {
        fs::read_to_string(&said).is_ok_and(|text| text.ends_with('\n'))
    });
    let answer = fs::read_to_string(&said).unwrap();
    assert!(answer.contains("message_sent"), "{answer}");
    if cfg!(target_os = "macos") {
        let sandboxed = |args: &str| {
            let profile = "/usr/bin/sandbox-exec -p '(version 1)(allow default)'";
            f.shell(&format!("{profile} {}", f.command(args)))
        };
        let sent = sent(&sandboxed(&format!("{mine} --request-id s")));
        assert_eq!(sent["from"], id(ALICE));
        let _hers = f.running(ALICE, &f.command("status --mine"));
        let status = sandboxed(&format!("status --mine --session {}", id(ALICE)));
        assert!(status.status.success(), "{status:?}");
    }
}

#[test]
fn a_refusal_names_only_live_sessions_of_this_workspace_and_process() {
    let f = Fixture::new();
    let elsewhere = f.base.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let elsewhere = elsewhere.display();
    let done = f.terminal(&format!("workspace add other '{elsewhere}' --request-id o"));
    assert!(done.status.success(), "{done:?}");
    let end = |session: &str| {
        let raw = session.strip_prefix("claude-code.").unwrap();
        let event = json!({"session_id": raw, "transcript_path": "/dev/null",
            "cwd": f.work(), "hook_event_name": "SessionEnd", "reason": "clear"});
        format!(
            "echo '{event}' | '{}' hook claude-code --state-dir '{}' --workspace work --root '{}' --budget-ms 4000",
            env!("CARGO_BIN_EXE_langspan"),
            f.state().display(),
            f.work().display()
        )
    };
    for one in [false, true] {
        let [first, second, ended] =
            ["first", "second", "ended"].map(|name| f.agent(&format!("{name}-{one}")));
        let away = format!("claude-code.away-{one}");
        let start = format!("session start {away} other --request-id {away}");
        assert!(f.terminal(&start).status.success(), "{start}");
        let mut steps = [&first, &ended, &away]
            .map(|session| {
                f.command(&format!(
                    "session attach-pid {session} $PPID --request-id p-{session}"
                ))
            })
            .to_vec();
        steps.push(end(&ended));
        if one {
            steps.push(end(&first));
        }
        let steps = steps.join(" >/dev/null && ");
        let message = f.command("message work 'x' --request-id m");
        let below = format!("{steps} >/dev/null && {message}");
        let error = refused(&f.below_without_a_hook(&second, &below));
        let ids = if one {
            format!("your session ID: {second}, or your own")
        } else {
            format!("one of these: {first}, {second}.")
        };
        assert!(error.contains(&ids), "{error}");
        assert!(error.contains("a terminal of your own"), "{error}");
    }
}

struct TmuxServer(std::path::PathBuf);

impl Drop for TmuxServer {
    fn drop(&mut self) {
        let mut stop = Process::new("tmux");
        let _ = stop.arg("-S").arg(&self.0).arg("kill-server").output();
    }
}

#[test]
fn a_pane_is_the_owners_only_with_a_viewer_and_a_shell_typed_into() {
    if Process::new("tmux").arg("-V").output().is_err() {
        return;
    }
    let f = Fixture::new();
    let server = TmuxServer(f.base.join("t"));
    let tmux = |args: &[&str]| {
        let mut tmux = Process::new("tmux");
        support::no_real_host(&mut tmux)
            .env_remove("LANGSPAN_TEST_HOST_PID")
            .env_remove("TMUX")
            .env_remove("STY")
            .env("TERM", "xterm")
            .arg("-S")
            .arg(&server.0)
            .args(["-f", "/dev/null"])
            .args(args)
            .current_dir(f.work());
        tmux
    };
    let run = |args: &[&str]| {
        let done = tmux(args).output().unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    };
    let from = |way: &str, start: &dyn Fn(&str)| {
        let said = f.base.join(way);
        let message = f.command(&format!("message work 'x' --request-id {way} --json"));
        start(&format!("{message} > '{}' 2>&1", said.display()));
        support::wait_until(way, Duration::from_secs(20), || {
            fs::read_to_string(&said).is_ok_and(|text| text.ends_with('\n'))
        });
        let answer: Value = serde_json::from_slice(&fs::read(&said).unwrap()).unwrap();
        answer["outcome"]["message"]["sender_source"].clone()
    };
    run(&["new-session", "-d", "-s", "person", "-x", "80", "-y", "24"]);
    let typed = |line: &str| run(&["send-keys", "-t", "person", line, "Enter"]);
    assert_eq!(from("nobody-watches", &typed), json!(null));
    let viewer = support::terminal::Session::lead(&tmux(&["attach", "-t", "person"]), 24, 80);
    support::wait_until("a viewer", Duration::from_secs(20), || {
        let seen = tmux(&["list-clients", "-t", "person"]).output().unwrap();
        !seen.stdout.is_empty()
    });
    assert_eq!(from("typed", &typed), json!("terminal"));
    let opened = |line: &str| run(&["new-window", "-d", "-t", "person", line]);
    assert_eq!(from("window", &opened), json!(null));
    let blind = |line: &str| typed(&format!("env -u TMUX {line}"));
    assert_eq!(from("blind", &blind), json!(null));
    let screen = |line: &str| typed(&format!("STY=1.s {line}"));
    assert_eq!(from("screen", &screen), json!(null));
    drop(server);
    drop(viewer);
}
