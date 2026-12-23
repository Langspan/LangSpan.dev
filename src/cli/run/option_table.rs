//! The option table: each command form in the help, every option the parser
//! knows, and what every command line of the two must show, whatever its
//! wording. Test code, shared by the binary's in-process check
//! (`run/option_matrix.rs`) and `tests/cli_golden.rs`, which runs a sample
//! of it through the binary (issue #458). The rules, not the messages, are
//! the contract: a wording change changes nothing here, and a new command
//! or option adds one line to its list.

use std::path::Path;

/// Each command form in the help, as a complete command line: a mutation
/// carries its `--request-id`. `ROOT`, `HOME2` and `PID` are filled in per
/// run.
pub(crate) const COMMANDS: &[&str] = &[
    "setup",
    "setup repository",
    "setup --interactive",
    "live",
    "swarm start --lead claude-code",
    "swarm start --headless --lead s1",
    "swarm join --session s1 --request-id r1",
    "swarm end --session s1 --summary text --request-id r1",
    "swarm add --session s1 --host claude-code --request-id r1",
    "swarm attach",
    "swarm attach s1 --member lead",
    "swarm message text",
    "swarm message text s1 --to lead",
    "swarm stop",
    "swarm stop s1",
    "swarm stop s1 --yes",
    "swarm end s1 --yes",
    "swarm view",
    "swarm view --follow",
    "swarm view s1 --member lead",
    "task add title --session s1 --request-id r1",
    "task claim t1 --session s1 --request-id r1",
    "task block t1 --session s1 --reason text --request-id r1",
    "task verify t1 --session s1 --evidence text --request-id r1",
    "task release t1 --session s1 --request-id r1",
    "task done t1 --session s1 --request-id r1",
    "task reopen t1 --session s1 --request-id r1",
    "task list --session s1",
    "demo",
    "daemon",
    "mcp",
    "wcp",
    "dashboard --json",
    "workspace add w ROOT --request-id r1",
    "workspace list",
    "workspace move w ROOT --request-id r1",
    "workspace remove w",
    "session list",
    "session show s1",
    "claim a.rs --session s1 --request-id r1",
    "release a.rs --session s1",
    "gate status",
    "session start s1 w --request-id r1",
    "session end s1 --request-id r1",
    "session attach-pid s1 PID --request-id r1",
    "intent set s1 a.rs --request-id r1",
    "intent end s1 --request-id r1",
    "reserve s1 adr 39 --request-id r1",
    "admit s1 a.rs --request-id r1",
    "complete s1 l1 --request-id r1",
    "brief s1 --request-id r1",
    "remote enable w --name n --request-id r1",
    "remote disable w --request-id r1",
    "remote outbox w",
    "remote sent w",
    "check run w --name n -- true",
    "check --mine -- true",
    "check status w",
    "review",
    "review handoff --summary text",
    "review resolve C1 --disposition addressed --evidence text",
    "check auto w",
    "wake enable w --host claude-code --request-id r1",
    "wake disable w --request-id r1",
    "check flaky w",
    "example list w",
    "example retire w e1 --request-id r1",
    "integrate check w --onto main --name n b -- true",
    "land w --onto main --name n b",
    "ship feat c1",
    "catch-up",
    "dispatch run --queue q",
    "dispatch status",
    "dispatch record-failure 12 1 deterministic --check verify --definition BLOB --tree TREE --cause failure",
    "dispatch retry 12",
    "dispatch worker-commit enable --branch work --root ROOT",
    "dispatch worker-commit disable --branch work --root ROOT",
    "dispatch worker-commit status",
    "dispatch worker-commit request --request-id r1 -m text",
    "promote",
    "land-queue w --onto main",
    "land-cancel w --onto main --request-id r1",
    "graph symbol w name",
    "graph references w name",
    "graph impact w a.rs",
    "graph path w from to",
    "graph map w",
    "plan w --units ROOT/units.json",
    "graph blind-spots w",
    "graph inflight w",
    "graph export w --out ROOT/index.jsonl",
    "graph import w --in ROOT/index.jsonl",
    "graph history w name",
    "refactor rename w --symbol a --to b",
    "refactor add-parameter w --symbol a --parameter p --default d",
    "refactor move w --symbol a --to f.rs",
    "refactor recipe w --name n",
    "check-write s1 a.rs",
    "recap w",
    "trail w",
    "today",
    "report w",
    "report ledger --since 2026-01-01T00:00:00Z --root ROOT",
    "report touches --from ROOT/touches.json --person a",
    "usage",
    "count",
    "collisions w",
    "collision resolve w c-1 --request-id r1",
    "git-trouble w",
    "briefing stats w",
    "tokens --onto main",
    "policy w",
    "policy set w conflict refuse --request-id r1",
    "remember w text --request-id r1",
    "forget w n1 --request-id r1",
    "decide w text a.rs --avoid line --request-id r1",
    "decisions w",
    "recall w words",
    "commit --mine -m text",
    "commit --shared -m text a.txt",
    "adopt s2",
    "git-hook install --root ROOT",
    "git-hook run pre-commit --root ROOT",
    "message w text --request-id r1",
    "handoff s1 text --request-id r1",
    "ack s1 m1 --request-id r1",
    "messages show w m1",
    "messages status w last",
    "messages retract w last --request-id r1",
    "doctor",
    "doctor restore --root ROOT",
    "hosts",
    "guidance",
    "guidance install --root ROOT --file AGENTS.md",
    "guidance remove --root ROOT --file AGENTS.md",
    "status",
    "status --mine",
    "status --all",
    "notify status",
    "websocket revoke web",
    "statusline",
    "watch --ndjson",
    "events",
    "events verify",
    "replay",
    "conformance run ROOT -- true",
    "conformance adapter",
    "compact",
    "changes w",
    "request REQUEST",
    "hook claude-code",
    "hooks install claude-code --workspace w --root ROOT",
    "hooks remove claude-code --root ROOT",
    "install",
    "uninstall",
];

/// Every option the parser knows, with a value valid for the commands that
/// take it.
pub(crate) const OPTIONS: &[(&str, Option<&str>)] = &[
    ("--json", None),
    ("--apply", None),
    ("--help", None),
    ("-h", None),
    ("--symbol", Some("name")),
    ("--tag", Some("t")),
    ("--tripwire", None),
    ("--keep", Some("line")),
    ("--avoid", Some("line")),
    ("--since-away", None),
    ("--since-seq", Some("3")),
    ("--open", None),
    ("--allow-network", None),
    ("--demo", None),
    ("--check-again", None),
    ("--sync", None),
    ("--merge", None),
    ("--dry-run", None),
    ("--follow", None),
    ("--submit", None),
    ("--alone", None),
    ("--ready", None),
    ("--rebase", None),
    ("--upstream-wins", None),
    ("--adapt-renames", None),
    ("--symbols", None),
    ("--publish-as-branch", None),
    ("--mine", None),
    ("--same-task", None),
    ("--detail", None),
    ("--rank", None),
    ("--renamed", None),
    ("--recent", None),
    ("--wait", None),
    ("--all", None),
    ("--skill", None),
    ("--purge", None),
    ("--create", None),
    ("--yes", None),
    ("--quarantine", None),
    ("--release-branch", None),
    ("--interactive", None),
    ("--verbose", None),
    ("--switch", None),
    ("--off", None),
    ("--state-dir", Some("STATE")),
    ("--request-id", Some("r2")),
    ("--summary", Some("text")),
    ("--changes", Some("event-types,mcp-tools")),
    ("--reads", Some("wire-protocol")),
    ("--kind", Some("rename")),
    ("--ttl-ms", Some("1000")),
    ("--after", Some("0")),
    ("--limit", Some("5")),
    ("--workspace", Some("w")),
    ("--root", Some("ROOT")),
    ("--budget-ms", Some("1000")),
    ("--event", Some("PreToolUse")),
    ("--settings", Some("ROOT/settings.json")),
    ("--prompt-summary", Some("off")),
    ("--code-briefing", Some("off")),
    ("--presence", Some("off")),
    ("--replay", Some("RESULTS")),
    ("--presence-minutes", Some("5")),
    ("--max-peers", Some("4")),
    ("--remote", Some("origin")),
    ("--name", Some("n")),
    ("--share-task", Some("on")),
    ("--share-messages", Some("on")),
    ("--onto", Some("main")),
    ("--timeout-s", Some("5")),
    ("--wait-s", Some("0")),
    ("--shared", None),
    ("--session", Some("s1")),
    ("--lead", Some("claude-code")),
    ("--headless", None),
    ("--with", Some("claude-code,claude-code")),
    ("--goal", Some("text")),
    ("--reason", Some("text")),
    ("--to", Some("s2")),
    ("--parameter", Some("p")),
    ("--default", Some("d")),
    ("--to-path", None),
    ("--now", None),
    ("--accept-push", Some("on")),
    ("--to-symbol", Some("Name")),
    ("--from", Some("s1")),
    ("--adopt", Some("s2")),
    ("--handoff", Some("s2")),
    ("--report", Some("notes.md")),
    ("--home", Some("HOME2")),
    ("--hosts", Some("claude-code")),
    ("--grok", Some("yes")),
    ("--listen", Some("127.0.0.1:0")),
    ("--allow-host", Some("mac.tailnet.invalid")),
    ("--token-file", Some("ROOT/dashboard.token")),
    ("--replay", Some("RESULTS")),
    ("-m", Some("text")),
    ("--message", Some("text")),
    ("--statusline", Some("on")),
    ("--ndjson", None),
    ("--width", Some("40")),
    ("--max-lines", Some("1")),
    ("--deadline-ms", Some("200")),
    ("--forget", Some("t1")),
    ("--since", Some("2026-01-01T00:00:00Z")),
    ("--sound", Some("on")),
    ("--depth", Some("1")),
    ("--path", Some("a.rs")),
    ("--out", Some("ROOT/out.jsonl")),
    ("--in", Some("ROOT/in.jsonl")),
    ("--units", Some("ROOT/units.json")),
    ("--before", Some("5")),
    ("--at", Some("1")),
    ("--keep-days", Some("90")),
    ("--month", Some("2026-01")),
    ("--weeks", Some("4")),
    ("--days", Some("3")),
    ("--format", Some("agents")),
    ("--file", Some("AGENTS.md")),
    ("--tools", Some("all")),
    ("--host", Some("claude-code")),
    ("--after-s", Some("600")),
    ("--max-per-day", Some("4")),
    ("--run-limit-s", Some("1800")),
    ("--mcp-tools", Some("all")),
    ("--wait-ms", Some("100")),
    ("--max-hops", Some("2")),
    ("--caller", Some("grok")),
    ("--mode", Some("between-steps")),
    ("--outline-reads", Some("on")),
    ("--usage", Some("on")),
    ("--queue", Some("ROOT/queue")),
    ("--check", Some("verify")),
    ("--definition", Some("BLOB")),
    ("--tree", Some("TREE")),
    ("--cause", Some("failure")),
    ("--max", Some("2")),
    ("--parked", Some("ROOT/parked")),
    ("--prompt", Some("ROOT/prompt.md")),
    ("--host-settings", Some("ROOT/agents.json")),
    ("--model", Some("sonnet")),
    ("--strong-model", Some("opus")),
    ("--refill", Some("5")),
    ("--every-s", Some("60")),
    ("--once", None),
    ("--branch", Some("work")),
    ("--checking-for", Some("text")),
    ("--unverified", Some("text")),
    ("--concern", Some("text")),
    ("--rev", Some("HEAD")),
    ("--until", Some("2026-01-02T00:00:00Z")),
    ("--runs", Some("ROOT/runs.json")),
    ("--junit", Some("ROOT")),
    ("--issues", Some("ROOT/issues.json")),
    ("--repo", Some("o/r")),
    ("--person", Some("b")),
    ("--save", Some("ROOT/saved.json")),
    ("--disposition", Some("addressed")),
    ("--evidence", Some("text")),
    ("--note", Some("text")),
    ("--pr", None),
    ("--title", Some("text")),
    ("--body-file", Some("ROOT/body.md")),
    ("--base", Some("main")),
];

/// The command line for `form` with `option` added before any `--`, its
/// placeholders filled in for `dir`.
pub(crate) fn command_line(
    form: &str,
    option: Option<(&str, Option<&str>)>,
    dir: &Path,
) -> Vec<String> {
    let fill = |word: &str| -> String {
        let root = dir.join("root");
        match word {
            "ROOT" => root.display().to_string(),
            "HOME2" => dir.join("home2").display().to_string(),
            "STATE" => dir.join("state").display().to_string(),
            "BLOB" => "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".to_owned(),
            "TREE" => "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
            "PID" => std::process::id().to_string(),
            "REQUEST" => format!(
                r#"{{"version":{},"request_id":"read","command":{{"op":"status"}}}}"#,
                langspan::protocol::PROTOCOL_VERSION
            ),
            _ => word.replace("ROOT/", &format!("{}/", root.display())),
        }
    };
    let mut words: Vec<String> = form.split_whitespace().map(fill).collect();
    if let Some((name, value)) = option {
        let at = words.iter().position(|w| w == "--").unwrap_or(words.len());
        let mut added = vec![name.to_owned()];
        added.extend(value.map(fill));
        words.splice(at..at, added);
    }
    words
}

const HELP_START: &str = "LangSpan — local cooperative coordination";
const NOT_VALID: &str = "option {option} is not valid for this command";

/// Makes `dir` ready for `form`: the root, two homes and the state
/// directory each command line expects. `dir/owner` is the home it runs in,
/// not `dir/home`: a pinned message showing a path under it would then read
/// as a real home path to `gate-checks content`.
pub(crate) fn prepare(form: &str, dir: &Path) {
    std::fs::create_dir_all(dir.join("root")).unwrap();
    std::fs::create_dir_all(dir.join("owner/.claude")).unwrap();
    std::fs::create_dir_all(dir.join("home2/.claude")).unwrap();
    if form == "daemon" || form == "setup" {
        std::fs::write(dir.join("state"), "").unwrap();
    } else {
        #[cfg(unix)]
        {
            std::fs::create_dir(dir.join("state")).unwrap();
            std::fs::set_permissions(
                dir.join("state"),
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )
            .unwrap();
        }
        #[cfg(windows)]
        langspan_windows::create_private_directory(&dir.join("state")).unwrap();
    }
}

/// What one command line did: its exit code, whether it printed the help or
/// anything else on stdout, and stderr, where every refusal of an option
/// goes.
pub(crate) struct Line {
    pub(crate) code: i32,
    pub(crate) help: bool,
    pub(crate) printed: bool,
    pub(crate) stderr: String,
}

pub(crate) fn result_of(code: i32, stdout: &str, stderr: &str) -> Line {
    Line {
        code,
        help: stdout.starts_with(HELP_START),
        printed: !stdout.trim().is_empty(),
        stderr: stderr.trim_end().to_owned(),
    }
}

/// Whether `line`, `form` run with `option` (`None`: alone), breaks a rule
/// of the table, and how:
/// - `--help` and `-h` print the help and exit 0, except for `hook`, which
///   only hosts run; nothing else prints it;
/// - every other line exits 0 or 1, never a panic's 101 or a signal;
/// - its stderr is structured log lines, and a failure says why: an error
///   line with a message, or a report on stdout (`doctor`); `git-hook run`
///   may also write plain `langspan: ` lines, which Git shows as they are;
/// - an option refused as not valid is the option named.
pub(crate) fn broken(form: &str, option: Option<&str>, line: &Line) -> Option<String> {
    let asked_for_help = matches!(option, Some("--help" | "-h")) && !form.starts_with("hook ");
    if line.help || asked_for_help {
        return (!(line.help && asked_for_help && line.code == 0)).then(|| {
            format!(
                "help printed: {}, exit {}, asked for: {asked_for_help}",
                line.help, line.code
            )
        });
    }
    if form.starts_with("claim ") && option == Some("--shared") {
        return (!(line.code == 2 && line.printed && line.stderr.is_empty())).then(|| {
            format!(
                "expected a printed shared-claim refusal, exit {}",
                line.code
            )
        });
    }
    if !matches!(line.code, 0 | 1) {
        return Some(format!("exit {}: {}", line.code, line.stderr));
    }
    let plain = form.starts_with("git-hook run");
    let mut failure_said = false;
    for text in line.stderr.lines() {
        if plain && text.starts_with("langspan: ") {
            failure_said = true;
            continue;
        }
        let fields = serde_json::from_str::<serde_json::Value>(text).ok();
        let (level, message) = match fields.as_ref().and_then(|v| v.as_object()) {
            Some(fields) => {
                let said = |key: &str| fields.get(key).and_then(serde_json::Value::as_str);
                let Some(level) = said("level") else {
                    return Some(format!("stderr line without a level: {text}"));
                };
                (level, said("message"))
            }
            None => {
                let message = ["commit --mine", "commit --shared", "land"]
                    .into_iter()
                    .filter(|action| {
                        let command = action.split(' ').next().unwrap_or(action);
                        form.starts_with(&format!("{command} "))
                    })
                    .find_map(|action| text.strip_prefix(&format!("langspan {action}: ")));
                if option == Some("--json") || message.is_none() {
                    return Some(format!("stderr line not a JSON object: {text}"));
                }
                ("error", message)
            }
        };
        failure_said |= level == "error" && message.is_some_and(|m| !m.is_empty());
        if let Some(message) = message
            && message.contains("is not valid for this command")
        {
            let named = option.map(|name| if name == "-m" { "--message" } else { name });
            let mut names = named.into_iter().chain(form.split_whitespace());
            if !names.any(|name| NOT_VALID.replace("{option}", name) == message) {
                return Some(format!("refused as not valid, naming another: {message}"));
            }
        }
    }
    (line.code == 1 && !failure_said && !line.printed)
        .then(|| format!("exit 1 without an error saying why: {}", line.stderr))
}

/// Whether `line` refused its option as not valid for the command.
pub(crate) fn refused_as_not_valid(line: &Line) -> bool {
    line.code == 1 && line.stderr.contains("is not valid for this command")
}
