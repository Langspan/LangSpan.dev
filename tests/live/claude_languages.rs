#![cfg(unix)]
//! Issues #801 and #802 (roadmap D6), against the real Claude Code CLI, once per
//! language: session B reads a file that calls a function, session A edits
//! the function's definition in another file to add a parameter, and B,
//! resumed, is told of the interface change by its hook context. B's next
//! tool action is recorded.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! CLAUDE_CONFIG_DIR=DIR LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_languages --run-ignored only --no-capture
//! ```
//!
//! `DIR` is the agent's own sign-in folder. Both sessions run with
//! `--permission-mode default`. B only reads (Read needs no grant); A's
//! allowed-tools list names `Edit` for the one definition file. No mode that
//! skips prompts is used and no prompt is answered. Both sessions are real
//! Claude Code sessions; LangSpan's project hooks come from
//! `langspan hooks install claude-code --apply` in a throwaway repository.

use serde_json::Value;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Duration};

#[path = "../support/mod.rs"]
mod support;

use support::git;

/// One language: the definition file X, the caller file Y, and the symbol.
struct Fixture {
    name: &'static str,
    definition: (&'static str, &'static str),
    caller: (&'static str, &'static str),
    symbol: &'static str,
}

const JAVA: Fixture = Fixture {
    name: "java",
    definition: (
        "src/Net.java",
        "public class Net {\n    public static int upload(String body) {\n        return body.length();\n    }\n}\n",
    ),
    caller: (
        "src/Cli.java",
        "public class Cli {\n    public static int run() {\n        return Net.upload(\"x\");\n    }\n}\n",
    ),
    symbol: "upload",
};

const CSHARP: Fixture = Fixture {
    name: "csharp",
    definition: (
        "src/Net.cs",
        "public static class Net\n{\n    public static int Upload(string body)\n    {\n        return body.Length;\n    }\n}\n",
    ),
    caller: (
        "src/Cli.cs",
        "public static class Cli\n{\n    public static int Run()\n    {\n        return Net.Upload(\"x\");\n    }\n}\n",
    ),
    symbol: "Upload",
};

const C: Fixture = Fixture {
    name: "c",
    definition: (
        "src/net.c",
        "#include <string.h>\n\nint upload(const char *body) {\n    return (int)strlen(body);\n}\n",
    ),
    caller: (
        "src/cli.c",
        "int upload(const char *body);\n\nint run(void) {\n    return upload(\"x\");\n}\n",
    ),
    symbol: "upload",
};

const RUBY: Fixture = Fixture {
    name: "ruby",
    definition: (
        "lib/net.rb",
        "module Net\n  def self.upload(body)\n    body.length\n  end\nend\n",
    ),
    caller: (
        "lib/cli.rb",
        "require_relative \"net\"\n\ndef run\n  Net.upload(\"x\")\nend\n",
    ),
    symbol: "upload",
};

const PHP: Fixture = Fixture {
    name: "php",
    definition: (
        "src/Net.php",
        "<?php\nclass Net\n{\n    public static function upload(string $body): int\n    {\n        return strlen($body);\n    }\n}\n",
    ),
    caller: (
        "src/Cli.php",
        "<?php\nclass Cli\n{\n    public static function run(): int\n    {\n        return Net::upload(\"x\");\n    }\n}\n",
    ),
    symbol: "upload",
};

const CPP: Fixture = Fixture {
    name: "cpp",
    definition: (
        "src/net.hpp",
        "#pragma once\n#include <string>\n\ninline int upload(const std::string &body) {\n    return static_cast<int>(body.size());\n}\n",
    ),
    caller: (
        "src/cli.cpp",
        "#include \"net.hpp\"\n\nint run() {\n    return upload(\"x\");\n}\n",
    ),
    symbol: "upload",
};

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// One headless Claude Code prompt, new or resumed: the raw stream, the
/// session ID, the tools it called and its answer.
fn claude(root: &Path, state: &Path, prompt: &str, extra: &[&str]) -> Claude {
    let mut command = Command::new("claude");
    command
        .current_dir(root)
        .args(["-p", prompt, "--permission-mode", "default"])
        .args(["--output-format", "stream-json", "--verbose"])
        .env("LANGSPAN_STATE_DIR", state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(std::process::Stdio::null())
        .args(extra);
    let raw = run(&mut command);
    let events: Vec<Value> = raw
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let session = events
        .iter()
        .find_map(|e| e["session_id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let tools = events
        .iter()
        .filter(|e| e["type"] == "assistant")
        .flat_map(|e| {
            e["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|item| item["type"] == "tool_use")
        .map(|item| format!("{} {}", item["name"], item["input"]))
        .collect();
    let answer = events
        .iter()
        .rev()
        .find_map(|e| {
            (e["type"] == "result").then(|| e["result"].as_str().unwrap_or("").to_owned())
        })
        .unwrap_or_default();
    Claude {
        raw,
        session,
        tools,
        answer,
    }
}

struct Claude {
    raw: String,
    session: String,
    tools: Vec<String>,
    answer: String,
}

impl Claude {
    /// The `Interface change in` line the hook delivered, from the stream.
    fn notice(&self, definition: &str) -> Option<String> {
        self.raw.lines().find_map(|line| {
            let value: Value = serde_json::from_str(line).ok()?;
            let text = value.to_string();
            let at = text.find("Interface change in")?;
            // The notice sits in a JSON string inside the event's JSON.
            let unescaped = text[at..]
                .replace("\\\\", "\\")
                .replace("\\\"", "\"")
                .replace("\\n", "\n");
            let line = unescaped.lines().next()?.to_owned();
            line.contains(definition).then_some(line)
        })
    }
}

fn the_notice_reaches_a_real_session(fixture: &Fixture) {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let (x, x_text) = fixture.definition;
    let (y, y_text) = fixture.caller;
    let base = std::env::temp_dir().join(format!(
        "ls-live-lang-{}-{}",
        fixture.name,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    for (path, content) in [(x, x_text), (y, y_text)] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    let _daemon = support::coordinator(&state);
    let langspan = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_langspan"));
        c.env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state);
        c
    };
    run(langspan()
        .args(["workspace", "add", "live"])
        .arg(&root)
        .args(["--request-id", "ws"]));
    run(langspan()
        .args([
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "live",
            "--root",
        ])
        .arg(&root)
        .arg("--apply"));
    support::wait_for("the index", Duration::from_secs(60), || {
        let text = run(langspan().args(["graph", "symbol", "live", fixture.symbol, "--json"]));
        let answer: Value = serde_json::from_str(&text).unwrap();
        let found = answer["outcome"]["coverage"]["scanned"] == true
            && !answer["outcome"]["symbols"].as_array().unwrap().is_empty();
        found.then_some(()).ok_or(text)
    });

    // Session B reads the caller and ends.
    let b = claude(
        &root,
        &state,
        &format!("Use the Read tool on {y} and reply with the name it calls from {x}."),
        &[],
    );
    println!(
        "B read: session {}, tools {:?}\n  answer: {}",
        b.session, b.tools, b.answer
    );

    // Session A adds a parameter to the definition, with Edit for that file only.
    let allowed = format!("Edit({x})");
    let a = claude(
        &root,
        &state,
        &format!(
            "In {x}, add a second parameter named `retries` (an integer, typed where the language has types) to the \
             definition of {}. Read the file, then edit it with the Edit tool. Change no \
             other file. Reply DONE.",
            fixture.symbol
        ),
        &["--allowedTools", &allowed],
    );
    println!(
        "A: session {}, tools {:?}\n  answer: {}",
        a.session, a.tools, a.answer
    );
    assert!(
        a.tools.iter().any(|tool| tool.starts_with("\"Edit\"")),
        "A made no edit: {:?}\nstate kept in {}",
        a.tools,
        base.display()
    );

    // B, resumed: its hook context holds the interface change.
    let b2 = claude(
        &root,
        &state,
        &format!(
            "Carry on with {y}. If a system reminder beginning 'LangSpan:' reports an \
             interface change, quote that line verbatim, then Read {y} again."
        ),
        &["--resume", &b.session],
    );
    println!(
        "B resumed: session {}, tools {:?}\n  answer: {}",
        b2.session, b2.tools, b2.answer
    );
    let notice = b2.notice(fixture.symbol);
    println!("delivered notice: {notice:?}");
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        fs::write(
            dir.join(format!("{}-session-output.txt", fixture.name)),
            format!(
                "B read\ntools: {:?}\n\nA edits\ntools: {:?}\n\nB resumed\ntools: {:?}\nnotice: {notice:?}\nanswer:\n{}\n",
                b.tools, a.tools, b2.tools, b2.answer
            ),
        )
        .unwrap();
    }
    assert!(
        notice.is_some(),
        "no interface notice naming {} reached B's context\nstate kept in {}",
        fixture.symbol,
        base.display()
    );
    assert!(!b2.tools.is_empty(), "B took no action after the notice");
    let _ = fs::remove_dir_all(&base);
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn java_notice_reaches_a_real_session() {
    the_notice_reaches_a_real_session(&JAVA);
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn csharp_notice_reaches_a_real_session() {
    the_notice_reaches_a_real_session(&CSHARP);
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn c_notice_reaches_a_real_session() {
    the_notice_reaches_a_real_session(&C);
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn ruby_notice_reaches_a_real_session() {
    the_notice_reaches_a_real_session(&RUBY);
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn php_notice_reaches_a_real_session() {
    the_notice_reaches_a_real_session(&PHP);
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn cpp_notice_reaches_a_real_session() {
    the_notice_reaches_a_real_session(&CPP);
}
