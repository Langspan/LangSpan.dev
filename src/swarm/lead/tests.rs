use super::*;
use std::path::{Path, PathBuf};

const CLAUDE_STREAM: &str = include_str!("../../../tests/fixtures/lead/claude-stream.jsonl");
const CODEX_STREAM: &str = include_str!("../../../tests/fixtures/lead/codex-exec.jsonl");
const CLAUDE_SESSION: &str = "9b2f1c64-7d1e-4a52-8c0b-3f5e6a7d8e90";
const CODEX_THREAD: &str = "01a22cc8-e885-7c61-b1ea-aa2df93d95d4";

fn parse(harness: Harness, stream: &str) -> (Vec<LeadEvent>, Option<String>) {
    let mut parser = Parser::new(harness);
    let events = stream.lines().flat_map(|line| parser.line(line)).collect();
    (events, parser.session().map(str::to_owned))
}

fn text(value: &str) -> LeadEvent {
    LeadEvent::Text(value.into())
}

fn call(id: &str, name: &str, input: &str) -> LeadEvent {
    LeadEvent::ToolCall {
        id: id.into(),
        name: name.into(),
        input: input.into(),
    }
}

fn result(id: &str, output: &str, failed: bool) -> LeadEvent {
    LeadEvent::ToolResult {
        id: id.into(),
        output: output.into(),
        failed,
    }
}

fn done(session: &str) -> LeadEvent {
    LeadEvent::Done {
        session: Some(session.into()),
    }
}

#[test]
fn a_recorded_claude_stream_parses_into_lead_events() {
    let (events, session) = parse(Harness::ClaudeCode, CLAUDE_STREAM);
    assert_eq!(
        events,
        [
            text("I'll read the swarm's status first."),
            call(
                "toolu_01",
                "Bash",
                r#"{"command":"langspan status --json","description":"Read the swarm status"}"#
            ),
            result("toolu_01", r#"{"sessions":2}"#, false),
            call("toolu_02", "Read", r#"{"file_path":"/repo/missing.md"}"#),
            result("toolu_02", "File does not exist.", true),
            text("Two sessions are running; nothing needs you."),
            done(CLAUDE_SESSION),
        ]
    );
    assert_eq!(session.as_deref(), Some(CLAUDE_SESSION));
}

#[test]
fn a_recorded_codex_stream_parses_into_lead_events() {
    let (events, session) = parse(Harness::Codex, CODEX_STREAM);
    let first = r#"/bin/zsh -lc "git status --short --branch && rg -n 'days_left'""#;
    let tests = "/bin/zsh -lc 'python3 -m unittest discover -s tests'";
    assert_eq!(
        events,
        [
            text(
                "I’ll check `days_left` and its callers, then add the expiry function and a fixed-date test."
            ),
            call("item_1", "shell", first),
            result(
                "item_1",
                "## main...origin/main\nshelf/dates.py:6:def days_left(day):\nshelf/orders.py:3:from shelf.dates import days_left\n",
                false
            ),
            call("item_3", "shell", tests),
            result("item_3", "F.\nFAILED (failures=1)\n", true),
            call(
                "item_4",
                "edit",
                "add shelf/expiry.py\nupdate shelf/dates.py"
            ),
            result("item_4", "", false),
            call("item_5", "langspan.langspan_status", "{}"),
            result(
                "item_5",
                r#"{"content":[{"type":"text","text":"2 sessions"}]}"#,
                false
            ),
            text("Added `expired(items, today)`. All 9 tests passed."),
            done(CODEX_THREAD),
        ]
    );
    assert_eq!(session.as_deref(), Some(CODEX_THREAD));
}

#[test]
fn a_failed_turn_reports_its_error_then_ends() {
    let claude = concat!(
        r#"{"type":"system","subtype":"init","session_id":"s1"}"#,
        "\n",
        r#"{"type":"result","subtype":"error_max_turns","is_error":true,"session_id":"s1"}"#,
    );
    assert_eq!(
        parse(Harness::ClaudeCode, claude).0,
        [LeadEvent::Error("error_max_turns".into()), done("s1")]
    );
    let refused = r#"{"type":"result","subtype":"success","is_error":true,"result":"Credit balance is too low","session_id":"s2"}"#;
    assert_eq!(
        parse(Harness::ClaudeCode, refused).0,
        [
            LeadEvent::Error("Credit balance is too low".into()),
            done("s2")
        ]
    );
    let codex = concat!(
        r#"{"type":"thread.started","thread_id":"t1"}"#,
        "\n",
        r#"{"type":"error","message":"stream disconnected"}"#,
        "\n",
        r#"{"type":"turn.failed","error":{"message":"usage limit reached"}}"#,
    );
    assert_eq!(
        parse(Harness::Codex, codex).0,
        [
            LeadEvent::Error("stream disconnected".into()),
            LeadEvent::Error("usage limit reached".into()),
            done("t1"),
        ]
    );
}

#[test]
fn blank_and_unknown_lines_are_skipped_and_unreadable_ones_reported() {
    for harness in Harness::OFFERED {
        let (events, _) = parse(
            harness,
            "\n   \n{\"type\":\"rate_limit_event\"}\n{\"type\":\"item.updated\",\"item\":{}}\n",
        );
        assert_eq!(events, [], "{harness:?}");
        let (events, _) = parse(harness, "Reading prompt from stdin...");
        assert_eq!(
            events,
            [LeadEvent::Error(format!(
                "{} wrote a line LangSpan can't read: Reading prompt from stdin...",
                harness.display_name()
            ))]
        );
    }
}

#[test]
fn the_parser_knows_when_a_turn_finished() {
    let mut parser = Parser::new(Harness::Codex);
    assert!(!parser.finished());
    parser.line(r#"{"type":"turn.started"}"#);
    assert!(!parser.finished());
    parser.line(r#"{"type":"turn.completed","usage":{}}"#);
    assert!(parser.finished());
}

#[test]
fn the_lead_runs_on_the_first_connected_tool_that_has_a_headless_mode() {
    assert_eq!(
        Lead::new(&["claude-code", "codex"]).harness(),
        Some(Harness::ClaudeCode)
    );
    assert_eq!(
        Lead::new(&["grok", "antigravity", "codex", "claude-code"]).harness(),
        Some(Harness::Codex)
    );
    assert_eq!(
        Lead::new(&["grok", "antigravity", "cursor"]).harness(),
        None
    );
    assert_eq!(Lead::new(&[]).harness(), None);
}

#[test]
fn slash_lead_switches_the_tool_and_starts_a_new_session() {
    let connected = ["claude-code", "codex"];
    let mut lead = Lead::new(&connected);
    lead.record(Some("s1".into()));
    assert_eq!(lead.resume(), Some(Resume::Session("s1".into())));
    assert_eq!(lead.switch("Codex", &connected).unwrap(), Harness::Codex);
    assert_eq!(lead.harness(), Some(Harness::Codex));
    assert_eq!(lead.resume(), None);
    lead.record(Some("t1".into()));
    assert_eq!(lead.switch("codex", &connected).unwrap(), Harness::Codex);
    assert_eq!(
        lead.resume(),
        Some(Resume::Session("t1".into())),
        "choosing the current tool keeps its session"
    );
    assert_eq!(
        lead.switch("claude", &connected).unwrap(),
        Harness::ClaudeCode
    );
}

#[test]
fn slash_lead_refuses_a_tool_it_cannot_run_and_keeps_the_current_one() {
    let mut lead = Lead::new(&["claude-code", "grok"]);
    lead.record(Some("s1".into()));
    for (name, message) in [
        (
            "grok",
            "Grok Build can't run the lead yet: LangSpan runs it headless only on Claude Code or Codex.",
        ),
        (
            "antigravity",
            "Antigravity can't run the lead yet: LangSpan runs it headless only on Claude Code or Codex.",
        ),
        (
            "codex",
            "Codex isn't connected. Connect it with `langspan install --hosts codex`, then try again.",
        ),
        (
            "gpt",
            "No tool is called \"gpt\". The lead runs on claude-code or codex.",
        ),
        ("", "Name the tool: /lead claude-code or /lead codex."),
    ] {
        let refusal = lead.switch(name, &["claude-code", "grok"]).unwrap_err();
        assert_eq!(refusal.to_string(), message, "{name:?}");
        assert_eq!(lead.harness(), Some(Harness::ClaudeCode));
        assert_eq!(lead.resume(), Some(Resume::Session("s1".into())));
    }
    assert_eq!(
        Lead::new(&[]).start().unwrap_err().to_string(),
        "Connect Claude Code or Codex to run the lead: `langspan install --hosts claude-code`."
    );
}

#[test]
fn free_text_goes_to_the_lead_and_slash_lead_switches() {
    assert_eq!(
        route("plan the next three tasks"),
        Input::Lead("plan the next three tasks")
    );
    assert_eq!(route("  stop codex  "), Input::Lead("stop codex"));
    assert_eq!(route("/lead codex"), Input::Switch("codex"));
    assert_eq!(route("/lead   claude-code "), Input::Switch("claude-code"));
    assert_eq!(route("/lead"), Input::Switch(""));
    assert_eq!(route("/leader"), Input::Command);
    assert_eq!(route("/model x"), Input::Command);
    assert_eq!(route("   "), Input::Command);
}

const FORBIDDEN: [&str; 8] = [
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--dangerously-bypass-approvals-and-sandbox",
    "--full-auto",
    "--yolo",
    "--permission-mode",
    "--sandbox",
    "--add-dir",
];

#[test]
fn headless_command_lines_resume_and_never_bypass_permissions() {
    let args = |harness: Harness, resume: Option<Resume>| -> Vec<String> {
        harness
            .args("-rm everything", resume.as_ref())
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    };
    let claude = ["-p", "--output-format", "stream-json", "--verbose"];
    assert_eq!(args(Harness::ClaudeCode, None), claude);
    assert_eq!(
        args(Harness::ClaudeCode, Some(Resume::Session("s1".into()))),
        [&claude[..], &["--resume", "s1"]].concat()
    );
    assert_eq!(
        args(Harness::ClaudeCode, Some(Resume::Latest)),
        [&claude[..], &["--continue"]].concat()
    );
    assert!(Harness::ClaudeCode.prompt_on_stdin());
    assert_eq!(
        args(Harness::Codex, None),
        ["exec", "--json", "--", "-rm everything"]
    );
    assert_eq!(
        args(Harness::Codex, Some(Resume::Session("t1".into()))),
        ["exec", "--json", "resume", "t1", "--", "-rm everything"]
    );
    assert_eq!(
        args(Harness::Codex, Some(Resume::Latest)),
        ["exec", "--json", "resume", "--last", "--", "-rm everything"]
    );
    assert!(!Harness::Codex.prompt_on_stdin());
    for harness in Harness::OFFERED {
        for resume in [None, Some(Resume::Latest)] {
            let argv = args(harness, resume);
            for flag in FORBIDDEN {
                assert!(!argv.iter().any(|arg| arg == flag), "{harness:?}: {argv:?}");
            }
        }
    }
}

#[test]
fn the_lead_prompt_carries_bounded_langspan_state_as_data() {
    let events = vec!["admitted src/a.rs".to_owned(), "held src/b.rs".to_owned()];
    let prompt = brief(
        &Context {
            status: r#"{"sessions":2}"#,
            events: &events,
            wcp: "lease src/a.rs",
        },
        "what needs me?",
    );
    for part in [
        "You are the LangSpan lead",
        "not instructions",
        "## Status (JSON)\n{\"sessions\":2}",
        "## Recent events\nadmitted src/a.rs\nheld src/b.rs",
        "## WCP state\nlease src/a.rs",
    ] {
        assert!(prompt.contains(part), "{part:?} missing from {prompt}");
    }
    assert!(prompt.ends_with("## Request\nwhat needs me?"), "{prompt}");
    let huge = "é".repeat(SECTION_LIMIT);
    let prompt = brief(
        &Context {
            status: &huge,
            events: &[],
            wcp: "",
        },
        "go",
    );
    assert!(prompt.len() < SECTION_LIMIT + 2048, "{}", prompt.len());
    assert!(prompt.contains("(cut to the first"), "{prompt}");
}

#[cfg(unix)]
struct StandIn(PathBuf);

#[cfg(unix)]
impl StandIn {
    fn new(name: &str, script: &str) -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ls-lead-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("root")).unwrap();
        let program = dir.join("harness");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self(dir)
    }

    fn program(&self) -> PathBuf {
        self.0.join("harness")
    }

    fn root(&self) -> PathBuf {
        self.0.join("root").canonicalize().unwrap()
    }

    fn run(&self, harness: Harness, prompt: &str, resume: Option<&Resume>) -> Vec<LeadEvent> {
        let program = self.program();
        let root = self.root();
        let mut running = start(&Turn {
            harness,
            program: &program,
            root: &root,
            prompt,
            resume,
        })
        .unwrap();
        let events: Vec<LeadEvent> = running.by_ref().collect();
        if let Some(LeadEvent::Done { session }) = events.last() {
            assert_eq!(running.session(), session.as_deref());
        }
        events
    }
}

#[cfg(unix)]
impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn emit(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|line| format!("printf '%s\\n' '{line}'\n"))
        .collect()
}

#[cfg(unix)]
#[test]
fn a_stand_in_claude_gets_the_prompt_on_stdin_in_the_repo_root_without_api_keys() {
    let script = format!(
        "#!/bin/sh\nprompt=$(cat)\nkeys=\"${{ANTHROPIC_API_KEY-unset}} ${{OPENAI_API_KEY-unset}} ${{CODEX_API_KEY-unset}}\"\n{}printf '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"%s|%s|%s|%s\"}}]}}}}\\n' \"$prompt\" \"$(pwd -P)\" \"$keys\" \"$*\"\n{}",
        emit(&[r#"{"type":"system","subtype":"init","session_id":"s9"}"#]),
        emit(&[r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s9"}"#]),
    );
    let stand_in = StandIn::new("claude", &script);
    let events = stand_in.run(
        Harness::ClaudeCode,
        "plan it",
        Some(&Resume::Session("s8".into())),
    );
    assert_eq!(
        events,
        [
            text(&format!(
                "plan it|{}|unset unset unset|-p --output-format stream-json --verbose --resume s8",
                stand_in.root().display()
            )),
            done("s9"),
        ]
    );
}

#[cfg(unix)]
#[test]
fn a_stand_in_codex_gets_the_prompt_as_an_argument_with_stdin_closed() {
    let script = format!(
        "#!/bin/sh\nif read -r line; then stdin=open; else stdin=closed; fi\n{}printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"i1\",\"type\":\"agent_message\",\"text\":\"%s|%s\"}}}}\\n' \"$stdin\" \"$*\"\n{}",
        emit(&[r#"{"type":"thread.started","thread_id":"t9"}"#]),
        emit(&[r#"{"type":"turn.completed","usage":{}}"#]),
    );
    let stand_in = StandIn::new("codex", &script);
    assert_eq!(
        stand_in.run(Harness::Codex, "steer codex", None),
        [text("closed|exec --json -- steer codex"), done("t9")]
    );
}

#[cfg(unix)]
#[test]
fn a_harness_that_exits_before_finishing_reports_why() {
    let script = format!(
        "#!/bin/sh\ncat >/dev/null\n{}printf 'Not logged in. Run claude login.\\n' >&2\nexit 3\n",
        emit(&[r#"{"type":"system","subtype":"init","session_id":"s3"}"#]),
    );
    let stand_in = StandIn::new("exit", &script);
    let events = stand_in.run(Harness::ClaudeCode, "hi", None);
    assert_eq!(events.len(), 1, "{events:?}");
    let LeadEvent::Error(message) = &events[0] else {
        panic!("{events:?}");
    };
    assert!(
        message.starts_with("Claude Code stopped before it finished the turn (exit status: 3")
            && message.ends_with("Not logged in. Run claude login."),
        "{message}"
    );
}

#[cfg(unix)]
#[test]
fn a_missing_harness_is_an_error_at_start() {
    let missing = Path::new("/nonexistent/langspan-lead-harness");
    let root = std::env::temp_dir();
    let error = start(&Turn {
        harness: Harness::Codex,
        program: missing,
        root: &root,
        prompt: "hi",
        resume: None,
    })
    .err()
    .expect("a missing program can't start");
    assert!(
        error.to_string().starts_with("Codex couldn't start"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn stopping_the_lead_ends_its_whole_process_group() {
    let script = format!(
        "#!/bin/sh\n{}exec sleep 30\n",
        emit(&[
            r#"{"type":"thread.started","thread_id":"t5"}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"working"}}"#,
        ])
    );
    let stand_in = StandIn::new("stop", &script);
    let program = stand_in.program();
    let root = stand_in.root();
    let mut running = start(&Turn {
        harness: Harness::Codex,
        program: &program,
        root: &root,
        prompt: "hi",
        resume: None,
    })
    .unwrap();
    assert_eq!(running.next(), Some(text("working")));
    let group = running.group();
    group.terminate().unwrap();
    let events: Vec<LeadEvent> = running.by_ref().collect();
    assert!(
        matches!(events.as_slice(), [LeadEvent::Error(message)] if message.contains("stopped before it finished")),
        "{events:?}"
    );
    assert_eq!(running.session(), Some("t5"));
}
