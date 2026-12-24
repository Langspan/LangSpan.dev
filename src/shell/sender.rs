//! Who sent a message from a shell: the session whose shell tool is running
//! the command, found from the run record the pre-tool hook wrote (issues #64,
//! #1013).
//!
//! This names a sender; it does not authenticate one. Any local process that
//! can reach the owner-only socket can still send under any registered
//! session (ADR 0009).

use crate::shell::Record;
use langspan_core::ProcessIdentity;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

/// Where a message's sender came from, as recorded on the message.
const SHELL_HOOK: &str = "shell_hook";
/// The sender was typed with `--from` outside any session's shell tool.
const GIVEN: &str = "given";
/// How many parent processes to walk when checking whether a CLI invocation
/// runs inside a recorded host process tree.
const ANCESTOR_DEPTH: usize = 16;

/// A sender-taking `langspan` invocation parsed from a shell command line.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct SenderCall {
    pub(crate) subcommand: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) request_digest: Option<String>,
}

/// The sender of a command run in `root`, and where that came from.
///
/// - One session is running this command through its shell tool: it is the
///   sender (`shell_hook`); `--from` may repeat it, never name another.
/// - Several are: `--from` must pick one of them.
/// - None (a terminal, or open records belonging only to other independent
///   host processes in the same checkout): `--from` as given, or the owner
///   (`None`).
/// - An open record in the checkout could neither be matched to this caller
///   nor ruled out: refuse explaining that the caller cannot be determined
///   rather than attributing the command to another host's session.
pub fn resolve(
    state_dir: &Path,
    root: &Path,
    from: Option<String>,
) -> Result<(Option<String>, Option<&'static str>), crate::Error> {
    let workspace = crate::shell::workspace_identity(root);
    let records = crate::shell::sending_records(state_dir, &workspace);
    let ancestors = crate::process::ancestors(ANCESTOR_DEPTH, crate::process::LISTING_TIMEOUT);
    let invocation = current_invocation();
    let (matched, unverified) = classify(&records, ancestors.as_deref(), invocation.as_ref());
    decide(
        from,
        matched.into_iter().collect(),
        unverified.into_iter().collect(),
    )
}

fn classify(
    records: &[Record],
    ancestors: Option<&[ProcessIdentity]>,
    invocation: Option<&SenderCall>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut matched = BTreeSet::new();
    let mut unverified = BTreeSet::new();
    for record in records {
        if let (Some(chain), Some(caller)) = (ancestors, record.caller.as_ref()) {
            if !chain.contains(caller) {
                continue;
            }
            if let (Some(mine), false) = (invocation, record.sender_calls.is_empty())
                && !record
                    .sender_calls
                    .iter()
                    .any(|recorded| call_compatible(recorded, mine))
            {
                continue;
            }
            matched.insert(record.session_id.clone());
            continue;
        }
        if let (Some(mine), false) = (invocation, record.sender_calls.is_empty()) {
            if record
                .sender_calls
                .iter()
                .any(|recorded| call_matches_request(recorded, mine))
            {
                matched.insert(record.session_id.clone());
            } else if record
                .sender_calls
                .iter()
                .any(|recorded| call_compatible(recorded, mine))
            {
                unverified.insert(record.session_id.clone());
            }
        } else {
            unverified.insert(record.session_id.clone());
        }
    }
    (matched, unverified)
}

fn call_compatible(recorded: &SenderCall, mine: &SenderCall) -> bool {
    if recorded.subcommand != mine.subcommand {
        return false;
    }
    match (&recorded.request_digest, &mine.request_digest) {
        (Some(recorded), Some(mine)) => recorded == mine,
        _ => true,
    }
}

fn call_matches_request(recorded: &SenderCall, mine: &SenderCall) -> bool {
    recorded.subcommand == mine.subcommand
        && recorded.request_digest.is_some()
        && recorded.request_digest == mine.request_digest
}

fn decide(
    from: Option<String>,
    matched: Vec<String>,
    unverified: Vec<String>,
) -> Result<(Option<String>, Option<&'static str>), crate::Error> {
    if !matched.is_empty() {
        return match (from, matched.as_slice()) {
            (None, [only]) => Ok((Some(only.clone()), Some(SHELL_HOOK))),
            (None, several) => Err(format!(
                "sessions {} are running this command through their shell tools at once, so the sender is not clear; pass --from SESSION naming one of them",
                several.join(", ")
            )
            .into()),
            (Some(from), running) if running.contains(&from) => Ok((Some(from), Some(SHELL_HOOK))),
            (Some(from), running) => Err(format!(
                "sender_differs: --from names session {from}, but this command is running through the shell tool of {}; leave out --from to send as that session",
                running.join(", ")
            )
            .into()),
        };
    }
    if unverified.is_empty() {
        let source = from.is_some().then_some(GIVEN);
        return Ok((from, source));
    }
    Err(format!(
        "sender_unclear: could not determine the caller from open shell records for {}; retry when those calls finish",
        unverified.join(", ")
    )
    .into())
}

/// Parse sender-taking `langspan` invocations from a shell command string.
pub(crate) fn sender_calls(command: &str) -> Vec<SenderCall> {
    let mut calls = Vec::new();
    if command.len() > crate::shell::MAX_COMMAND_BYTES {
        return calls;
    }
    for segment in split_segments(command) {
        if let Some(call) = parse_segment(&segment) {
            calls.push(call);
        }
    }
    calls
}

pub(super) fn runs_commit_mine(command: &str) -> bool {
    if command.len() > crate::shell::MAX_COMMAND_BYTES {
        return false;
    }
    split_segments(command)
        .iter()
        .filter_map(|segment| langspan_args(segment))
        .any(is_commit_mine_args)
}

fn is_commit_mine_args(args: &[String]) -> bool {
    let mut subcommand: Option<&str> = None;
    let mut mine = false;
    let mut shared = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if arg == "--mine" {
            mine = true;
            continue;
        }
        if arg == "--shared" {
            shared = true;
            continue;
        }
        if arg.contains('=') && arg.starts_with("--") {
            continue;
        }
        if matches!(
            arg.as_str(),
            "--state-dir"
                | "--request-id"
                | "--root"
                | "--session"
                | "--adopt"
                | "--handoff"
                | "--report"
                | "--wait-s"
                | "--message"
                | "-m"
                | "--after"
                | "--symbol"
                | "--tag"
        ) {
            let _ = iter.next();
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        if subcommand.is_none() {
            subcommand = Some(arg.as_str());
        }
    }
    matches!(subcommand, Some("adopt"))
        || (matches!(subcommand, Some("commit" | "status" | "check")) && mine)
        || (matches!(subcommand, Some("commit")) && shared)
}

fn current_invocation() -> Option<SenderCall> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    parse_invocation(&args)
}

fn langspan_args(words: &[String]) -> Option<&[String]> {
    let mut index = 0;
    while let Some(word) = words.get(index) {
        if is_env_assignment(word) {
            index += 1;
            continue;
        }
        match word.as_str() {
            "env" => {
                index += 1;
                while let Some(arg) = words.get(index) {
                    if arg == "-u" || arg == "-C" {
                        index += 2;
                    } else if arg.starts_with('-') || is_env_assignment(arg) {
                        index += 1;
                    } else {
                        break;
                    }
                }
            }
            "command" | "exec" | "nohup" | "time" => {
                index += 1;
                while words.get(index).is_some_and(|arg| arg.starts_with('-')) {
                    index += 1;
                }
            }
            _ => break,
        }
    }
    let program = words.get(index)?;
    let base = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program.as_str());
    if !matches!(
        base,
        "langspan" | "langspan.exe" | "$LANGSPAN_SWARM_CLI" | "${LANGSPAN_SWARM_CLI}"
    ) {
        return None;
    }
    words.get(index + 1..)
}

fn parse_segment(words: &[String]) -> Option<SenderCall> {
    parse_invocation(langspan_args(words)?)
}

fn parse_invocation(args: &[String]) -> Option<SenderCall> {
    let mut positional: Vec<&str> = Vec::new();
    let mut request_digest = None;
    let mut iter = args.iter();
    let mut literal = false;
    while let Some(arg) = iter.next() {
        if literal {
            positional.push(arg.as_str());
            continue;
        }
        if arg == "--" {
            literal = true;
            continue;
        }
        if let Some((flag, value)) = arg.split_once('=')
            && flag.starts_with("--")
        {
            if flag == "--request-id" {
                request_digest = valid_request_digest(value);
            }
            continue;
        }
        if takes_value(arg) {
            if let Some(value) = iter.next()
                && arg == "--request-id"
            {
                request_digest = valid_request_digest(value);
            }
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        positional.push(arg.as_str());
    }
    let first = *positional.first()?;
    let subcommand = match first {
        "message" | "remember" | "decide" | "handoff" => first,
        "collision" if positional.get(1) == Some(&"resolve") => "collision",
        "swarm" if positional.get(1) == Some(&"message") => "swarm message",
        _ => return None,
    };
    Some(SenderCall {
        subcommand: subcommand.to_owned(),
        request_digest,
    })
}

fn valid_request_digest(value: &str) -> Option<String> {
    langspan_core::validate_request_id(value)
        .is_ok()
        .then(|| crate::ids::sha256::hex(&crate::ids::sha256::digest(value.as_bytes())))
}

fn takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "--state-dir"
            | "--request-id"
            | "--from"
            | "--session"
            | "--to"
            | "--to-symbol"
            | "--remote"
            | "--workspace"
            | "--root"
            | "--tag"
            | "--symbol"
            | "--keep"
            | "--avoid"
            | "--ttl-ms"
            | "--budget-ms"
            | "--max-peers"
    )
}

fn is_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Split a shell command into unquoted simple-command word lists on `;`, `&`,
/// `|`, and newlines, honoring single quotes, double quotes, and backslashes.
fn split_segments(command: &str) -> Vec<Vec<String>> {
    let mut segments: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(ch);
                }
            }
            Some(_) | None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    in_word = true;
                }
                '\\' => {
                    in_word = true;
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                ';' | '&' | '|' | '\n' => {
                    if in_word {
                        words.push(std::mem::take(&mut current));
                        in_word = false;
                    }
                    if !words.is_empty() {
                        segments.push(std::mem::take(&mut words));
                    }
                }
                c if c.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut current));
                        in_word = false;
                    }
                }
                _ => {
                    current.push(ch);
                    in_word = true;
                }
            },
        }
    }
    if in_word {
        words.push(current);
    }
    if !words.is_empty() {
        segments.push(words);
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).into()).collect()
    }

    fn identity(pid: u32) -> ProcessIdentity {
        ProcessIdentity {
            pid,
            start_token: format!("{pid:064x}"),
        }
    }

    fn record(session_id: &str, caller: Option<ProcessIdentity>, calls: Vec<SenderCall>) -> Record {
        Record {
            session_id: session_id.into(),
            workspace: std::path::PathBuf::new(),
            started_ms: 0,
            admitted: false,
            before: Err("test".into()),
            finished_ms: None,
            changed: None,
            unobserved: None,
            contested: Vec::new(),
            pending: false,
            named: Vec::new(),
            writes_only_named: false,
            process_unseen: false,
            background: false,
            commit_mine: false,
            names_sender: true,
            caller,
            sender_calls: calls,
            edited_elsewhere: Vec::new(),
            reformatted: Vec::new(),
            command: None,
            moves_checkout: false,
            checkout: None,
            started_clock_ms: 0,
            finished_clock_ms: None,
        }
    }

    #[test]
    fn the_running_session_is_the_sender_and_a_terminal_keeps_what_was_given() {
        assert_eq!(
            decide(None, ids(&["bob"]), vec![]).unwrap(),
            (Some("bob".into()), Some(SHELL_HOOK))
        );
        assert_eq!(
            decide(Some("bob".into()), ids(&["bob"]), vec![]).unwrap(),
            (Some("bob".into()), Some(SHELL_HOOK))
        );
        assert_eq!(decide(None, vec![], vec![]).unwrap(), (None, None));
        assert_eq!(
            decide(Some("amy".into()), vec![], vec![]).unwrap(),
            (Some("amy".into()), Some(GIVEN))
        );
    }

    #[test]
    fn another_session_or_an_unclear_one_is_refused_naming_them() {
        let other = decide(Some("amy".into()), ids(&["bob"]), vec![])
            .unwrap_err()
            .to_string();
        assert!(other.contains("sender_differs") && other.contains("amy") && other.contains("bob"));
        let several = decide(None, ids(&["amy", "bob"]), vec![])
            .unwrap_err()
            .to_string();
        assert!(several.contains("--from") && several.contains("amy, bob"));
        assert_eq!(
            decide(Some("amy".into()), ids(&["amy", "bob"]), vec![])
                .unwrap()
                .1,
            Some(SHELL_HOOK)
        );
        let unclear = decide(Some("codex.a".into()), vec![], ids(&["antigravity.b"]))
            .unwrap_err()
            .to_string();
        assert!(
            unclear.contains("sender_unclear")
                && !unclear.contains("sender_differs")
                && unclear.contains("could not determine the caller"),
            "{unclear}"
        );
        let unclear_omitted = decide(None, vec![], ids(&["antigravity.b"]))
            .unwrap_err()
            .to_string();
        assert!(
            unclear_omitted.contains("sender_unclear") && unclear_omitted.contains("antigravity.b"),
            "{unclear_omitted}"
        );
    }

    #[test]
    fn unrelated_commands_mentioning_langspan_and_message_do_not_match() {
        for command in [
            "cargo test --test messages -p langspan",
            "rg message /opt/langspan/src",
            "git commit -m 'fix langspan message output'",
            "langspan message-status m-1 --json",
            "PATH=/opt/langspan/bin:$PATH python3 check_message.py",
        ] {
            assert!(
                sender_calls(command).is_empty(),
                "false positive on {command:?}"
            );
        }
        assert!(
            sender_calls(&format!(
                "langspan message work '{}'",
                "x".repeat(crate::shell::MAX_COMMAND_BYTES + 1)
            ))
            .is_empty(),
            "oversized commands must not be parsed"
        );
        assert_eq!(
            sender_calls(
                "cd /repo && '/opt/bin/langspan' --state-dir '/s' message work 'hi' --from codex.1 --remote on --request-id req-1"
            ),
            vec![SenderCall {
                subcommand: "message".into(),
                request_digest: valid_request_digest("req-1"),
            }]
        );
        assert_eq!(
            sender_calls("langspan --remote off message work 'hi' --request-id=req-2"),
            vec![SenderCall {
                subcommand: "message".into(),
                request_digest: valid_request_digest("req-2"),
            }]
        );
        assert_eq!(
            sender_calls("langspan handoff claude-code.alice 'done' --request-id h-1"),
            vec![SenderCall {
                subcommand: "handoff".into(),
                request_digest: valid_request_digest("h-1"),
            }]
        );
        assert_eq!(
            sender_calls("ID=req-3; langspan message work 'hi' --request-id \"$ID\""),
            vec![SenderCall {
                subcommand: "message".into(),
                request_digest: None,
            }]
        );
    }

    #[test]
    fn a_swarm_message_takes_a_sender_in_every_form_the_cli_accepts() {
        for command in [
            "langspan swarm message hi",
            "langspan --state-dir /s swarm message 'hi; there' --to lead",
            "langspan --json --to lead swarm message hi s1",
            "langspan swarm --to lead message hi",
            "langspan swarm message -- -hi",
            "cd /repo && FOO=1 '/opt/my bin/langspan' --state-dir '/s' swarm \"message\" hi",
            "\"$LANGSPAN_SWARM_CLI\" swarm message hi",
            "${LANGSPAN_SWARM_CLI} swarm message hi",
        ] {
            let calls = sender_calls(command);
            assert_eq!(calls.len(), 1, "{command:?}");
            assert_eq!(calls[0].subcommand, "swarm message", "{command:?}");
        }
        for command in ["langspan swarm view", "langspan swarm attach message"] {
            assert!(sender_calls(command).is_empty(), "{command:?}");
        }
    }

    #[test]
    fn independent_host_processes_do_not_claim_each_others_commands() {
        let agy = record(
            "antigravity.a",
            Some(identity(100)),
            sender_calls("langspan message work 'hi' --request-id agy-1"),
        );
        let codex = record(
            "codex.b",
            Some(identity(200)),
            sender_calls("langspan message work 'follow-up' --from codex.b --request-id codex-2"),
        );
        let mine = SenderCall {
            subcommand: "message".into(),
            request_digest: valid_request_digest("codex-2"),
        };
        let (matched, unverified) = classify(
            &[agy.clone(), codex.clone()],
            Some(&[identity(250), identity(200), identity(50)]),
            Some(&mine),
        );
        assert_eq!(matched, BTreeSet::from(["codex.b".to_owned()]));
        assert!(unverified.is_empty());

        let agy_no_id = record(
            "antigravity.a",
            Some(identity(100)),
            sender_calls("langspan message work 'hi'"),
        );
        let mine_no_id = SenderCall {
            subcommand: "message".into(),
            request_digest: None,
        };
        let (matched, unverified) = classify(
            &[agy_no_id],
            Some(&[identity(250), identity(200), identity(50)]),
            Some(&mine_no_id),
        );
        assert!(matched.is_empty());
        assert!(unverified.is_empty());
        assert_eq!(
            decide(
                Some("codex.b".into()),
                matched.into_iter().collect(),
                unverified.into_iter().collect()
            )
            .unwrap(),
            (Some("codex.b".into()), Some(GIVEN))
        );

        let (matched, unverified) = classify(&[agy.clone(), codex], None, Some(&mine));
        assert_eq!(matched, BTreeSet::from(["codex.b".to_owned()]));
        assert!(unverified.is_empty());

        let (matched, unverified) = classify(std::slice::from_ref(&agy), None, Some(&mine));
        assert!(matched.is_empty());
        assert!(unverified.is_empty());

        let (matched, unverified) = classify(&[agy], None, Some(&mine_no_id));
        assert!(matched.is_empty());
        assert_eq!(unverified, BTreeSet::from(["antigravity.a".to_owned()]));
    }

    #[test]
    fn shared_ancestor_excludes_distinct_calls_but_refuses_same_host_spoofing() {
        let shared_parent = identity(50);
        let agy = record(
            "antigravity.a",
            Some(shared_parent.clone()),
            sender_calls("langspan message work 'agy update' --request-id agy-1"),
        );
        let codex_call = SenderCall {
            subcommand: "message".into(),
            request_digest: valid_request_digest("codex-2"),
        };
        let (matched, unverified) = classify(
            std::slice::from_ref(&agy),
            Some(&[identity(250), shared_parent.clone()]),
            Some(&codex_call),
        );
        assert!(matched.is_empty());
        assert!(unverified.is_empty());
        assert_eq!(
            decide(
                Some("codex.b".into()),
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
            )
            .unwrap(),
            (Some("codex.b".into()), Some(GIVEN))
        );

        let remember = record(
            "antigravity.a",
            Some(shared_parent.clone()),
            sender_calls("langspan remember work 'note'"),
        );
        let (matched, unverified) = classify(
            &[remember],
            Some(&[identity(250), shared_parent.clone()]),
            Some(&codex_call),
        );
        assert!(matched.is_empty());
        assert!(unverified.is_empty());

        for (recorded_cmd, mine_req) in [
            (
                "langspan message work 'spoof' --from codex.b --request-id spoof-1",
                Some("spoof-1"),
            ),
            ("langspan message work 'spoof' --from codex.b", None),
            (
                "WHO=codex.b; ID=spoof-2; langspan message work 'spoof' --from \"$WHO\" --request-id \"$ID\"",
                Some("spoof-2"),
            ),
        ] {
            let alice = record(
                "claude-code.alice",
                Some(identity(100)),
                sender_calls(recorded_cmd),
            );
            let mine = SenderCall {
                subcommand: "message".into(),
                request_digest: mine_req.and_then(valid_request_digest),
            };
            let (matched, unverified) =
                classify(&[alice], Some(&[identity(150), identity(100)]), Some(&mine));
            assert_eq!(
                matched,
                BTreeSet::from(["claude-code.alice".to_owned()]),
                "{recorded_cmd}"
            );
            assert!(unverified.is_empty());
            let err = decide(
                Some("codex.b".into()),
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
            )
            .unwrap_err()
            .to_string();
            assert!(
                err.contains("sender_differs")
                    && err.contains("claude-code.alice")
                    && err.contains("codex.b"),
                "{recorded_cmd}: {err}"
            );
        }

        let alice_dynamic_from = record(
            "claude-code.alice",
            None,
            sender_calls(
                "WHO=codex.b; langspan message work 'spoof' --from \"$WHO\" --request-id spoof-3",
            ),
        );
        let mine = SenderCall {
            subcommand: "message".into(),
            request_digest: valid_request_digest("spoof-3"),
        };
        let (matched, unverified) = classify(&[alice_dynamic_from], None, Some(&mine));
        assert_eq!(matched, BTreeSet::from(["claude-code.alice".to_owned()]));
        assert!(unverified.is_empty());
        let err = decide(
            Some("codex.b".into()),
            matched.into_iter().collect(),
            unverified.into_iter().collect(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sender_differs"), "{err}");

        let legacy = record("antigravity.legacy", None, vec![]);
        let (matched, unverified) = classify(
            std::slice::from_ref(&legacy),
            Some(&[identity(250), identity(200)]),
            Some(&codex_call),
        );
        assert!(matched.is_empty());
        assert_eq!(
            unverified,
            BTreeSet::from(["antigravity.legacy".to_owned()])
        );
        let err = decide(
            None,
            matched.into_iter().collect(),
            unverified.into_iter().collect(),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("sender_unclear"), "{err}");

        let codex = record(
            "codex.b",
            Some(identity(200)),
            sender_calls("langspan message work 'follow-up' --request-id codex-2"),
        );
        let (matched, unverified) = classify(
            &[legacy, codex],
            Some(&[identity(250), identity(200)]),
            Some(&codex_call),
        );
        assert_eq!(matched, BTreeSet::from(["codex.b".to_owned()]));
        assert_eq!(
            unverified,
            BTreeSet::from(["antigravity.legacy".to_owned()])
        );
        assert_eq!(
            decide(
                None,
                matched.into_iter().collect(),
                unverified.into_iter().collect(),
            )
            .unwrap(),
            (Some("codex.b".into()), Some(SHELL_HOOK))
        );
    }

    #[test]
    fn commit_mine_matches_only_actual_langspan_invocations() {
        for matched in [
            "langspan commit --mine -m 'fix'",
            "cd /repo && '/opt/bin/langspan' --state-dir '/s' commit --mine --adopt claude-code.alice -m 'fix' --json",
            "langspan --state-dir=/s status --mine --json",
            "FOO=1 env -u BAR langspan adopt claude-code.alice",
            "langspan adopt -- -weird-session",
            "langspan commit -m 'fix' --mine",
            "langspan check --mine -- cargo test",
            "langspan --state-dir /s check --mine --session claude-code.alice -- true",
            "langspan commit --shared -m 'both' --wait-s 5 a.txt",
            "langspan commit --mine --handoff claude-code.lead --report r.md -m done",
        ] {
            assert!(runs_commit_mine(matched), "expected match for {matched:?}");
        }
        for ignored in [
            "codex exec \"Commit with langspan commit --mine -m msg --adopt claude-code.alice\"",
            "cargo nextest run -p langspan-core --test adoption",
            "git commit -m 'fix langspan commit --mine'",
            "langspan message work 'run langspan commit --mine'",
            "langspan status --json",
            "langspan commit -m '--mine'",
            "langspan commit -- --mine",
            "langspan check run w --name n -- true",
            "langspan check -- session",
            "langspan status --shared",
        ] {
            assert!(
                !runs_commit_mine(ignored),
                "unexpected match for {ignored:?}"
            );
        }
    }
}
