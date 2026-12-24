//! Who speaks, for every way in: an agent as its own session or not at all,
//! the owner only from a terminal of their own, and anyone else as unknown.

use super::*;
use std::io::Read;

const STEP: &str = "with your session ID";

/// The last recorded shell call in `fixture` whose text has each of `with`.
fn shell_call(fixture: &str, with: &[&str]) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let text = fs::read_to_string(path.join(fixture)).unwrap();
    text.lines()
        .rfind(|line| with.iter().all(|part| line.contains(part)))
        .map(|line| serde_json::from_str(line).unwrap())
        .unwrap_or_else(|| panic!("{fixture} has a shell call with {with:?}"))
}

impl Fixture {
    /// The recorded `event` of a host, in this checkout and running `command`.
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

    /// A new session, for one process: LangSpan keeps the first it is told.
    fn agent(&self, name: &str) -> String {
        let session = format!("claude-code.{name}");
        let start = format!("session start {session} work --request-id s-{name}");
        assert!(self.terminal(&start).status.success(), "{start}");
        session
    }

    /// `command` run below a process that LangSpan knows as `session`'s,
    /// without a hook that saw it.
    fn below(&self, session: &str, command: &str) -> Output {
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

    /// A host process of its own whose pre-tool hook saw `session` start
    /// `command`, still running.
    fn running(&self, session: &str, command: &str) -> support::Owned {
        let event = json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Bash", "tool_use_id": "open", "tool_input": {"command": command},
        });
        let file = self.base.join("event.json");
        fs::write(&file, event.to_string()).unwrap();
        let hook = format!(
            "{} --workspace work --root '{}' --budget-ms 4000 < '{}' > /dev/null; exit $?",
            self.command("hook claude-code"),
            self.work().display(),
            file.display()
        );
        let mut host = support::Owned::spawn(
            support::no_real_host(&mut Process::new("/bin/sh"))
                .args([
                    "-c",
                    "/bin/sh -c \"$1\"; echo ready; read -r end",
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

    /// `langspan ARGS` typed by a person in a terminal of their own.
    pub(super) fn person(&self, args: &str) -> (bool, String) {
        let mut shell = Process::new("/bin/sh");
        shell.args(["-c", &self.command(args)]);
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
        // Antigravity's ID also ends with its workspace.
        let from = message["from"].as_str().unwrap();
        let from = from.split(".w").next().unwrap();
        assert_eq!(from, session, "{host} {n}");
        assert_eq!(message["sender_source"], "shell_hook", "{host} {n}");
        let withdrawn = f.shell(&f.command(&format!(
            "messages retract work last --request-id r-{n} --json"
        )));
        assert!(withdrawn.status.success(), "{session}: {withdrawn:?}");
        let ended = f.state().join("shell");
        fs::remove_dir_all(ended).unwrap();
    }
}

/// Every way in, from a script no hook could read and with none of the
/// host's environment.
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
            let error = refused(&f.below(&mine, run));
            assert!(
                error.contains(STEP) && error.contains(flag) && error.contains(&mine),
                "{words} by {run}: {error}"
            );
        }
        let another = format!("{} {flag} {}", f.command(words), id(BOB));
        let error = refused(&f.below(&f.agent(&format!("claims-{n}")), &another));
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
        let error = refused(&f.below(&f.agent(&format!("acts-{n}")), &another));
        assert!(error.contains("sender_differs"), "{another}: {error}");
    }
    assert_eq!(f.sent_messages(), 0);
    let mine = f.agent("named");
    let own = format!("message work 'x' --from {mine} --request-id own --json");
    let own = sent(&f.below(&mine, &f.command(&own)));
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

    // A program of nobody known: no agent above it, and no terminal.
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
    let serve = format!("(cat calls.jsonl; sleep 3) | {}", f.command("mcp"));
    let output = f.below(&id(ALICE), &serve);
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
